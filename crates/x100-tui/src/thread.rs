//! What an agent is working on, as a thread: what its driver was given, said and thought, each
//! call with its result, the subagents it started, and what x100 did about its actions.
//!
//! **Decided by the owner, 2026-12-03:** threads rather than terminals, for agents and
//! subagents. It is the desktop app's thread pane in text (`x100_client::thread_view` gives both
//! the same items and words). One thread is shown at a time: the agent's current run, another run
//! it is in (an agent may serve two tasks at once, each in a driver of its own), an earlier one, or
//! a subagent's under one of them, with a way back to the thread that started it.
//!
//! The raw terminal of a terminal driver is behind a toggle. A prompt that no row of its session
//! holds is there and nowhere else: it is replayed from the daemon's record at the sizes it was
//! drawn at, then followed live, without the program's own input box.

use std::collections::{HashMap, HashSet};

use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use x100_client::chrome::Chrome;
use x100_client::thread_view as tv;
use x100_client::{Client, ClientError};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, DriverId, ProjectId};
use x100_core::terminal::{Chunk, ChunkKind};
use x100_core::thread::{Cursor, Row, RowItem, ThreadInfo, ThreadKey, View};
use x100_core::transcript::Item as Entry;
use x100_proto::{ErrorCode, ListThreads};

use crate::msg::Msg;

/// Until a terminal's first chunk gives its size: the size the daemon starts terminals at.
const DEFAULT_SIZE: (u16, u16) = (40, 100);

pub struct Screen {
    pub driver: DriverId,
    pub parser: vt100::Parser,
    /// The known layout of the driver's program, whose box is not shown.
    chrome: Option<Chrome>,
    pub state: ScreenState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenState {
    /// Waiting for the daemon to take the subscription.
    Opening,
    Following,
    /// The daemon will not show this driver's terminal, in words.
    Refused(String),
}

impl Screen {
    /// The rows shown: the screen's down to its program's box.
    pub fn rows(&self) -> Vec<String> {
        let mut rows = self.screen_rows();
        rows.truncate(rows.len() - self.chrome_rows());
        rows
    }

    fn screen_rows(&self) -> Vec<String> {
        let screen = self.parser.screen();
        screen.rows(0, screen.size().1).collect()
    }

    /// How many rows at the bottom of the screen are the program's box.
    fn chrome_rows(&self) -> usize {
        self.chrome.map_or(0, |c| c.rows(&self.screen_rows()))
    }

    /// The rows the program is asked to draw for a page `rows` high: its box's rows under them.
    fn rows_for(&self, rows: u16) -> u16 {
        rows.saturating_add(u16::try_from(self.chrome_rows()).unwrap_or(u16::MAX))
    }
}

struct Loaded {
    key: ThreadKey,
    pub view: View,
    /// Why the thread is not being followed now, while the follow is being opened again.
    notice: Option<String>,
    follow: JoinHandle<()>,
}

pub struct ThreadUi {
    pub agent: AgentId,
    project: ProjectId,
    token: u64,
    client: Client,
    tx: UnboundedSender<Msg>,
    handle: tokio::runtime::Handle,
    /// Every thread of the agent known, its subagents' too.
    infos: Vec<ThreadInfo>,
    /// The agent's threads have been listed at least once.
    listed: bool,
    /// The run picked, `None` while the view follows the current one.
    run: Option<ThreadKey>,
    /// The subagents opened one under another, from the run: the last is the thread shown.
    pub path: Vec<ThreadKey>,
    loaded: Option<Loaded>,
    concurrent: HashMap<ThreadKey, Loaded>,
    pub history: HashMap<ThreadKey, View>,
    reading: Option<JoinHandle<()>>,
    pub history_error: Option<String>,
    /// The rows opened, by thread: a row opened in one subagent's thread is not open in another,
    /// and is as it was left when its thread is shown again. The agent's own runs are one thread,
    /// whose row keys already name their run, so what is open stays open when another run starts.
    expanded: HashMap<Option<ThreadKey>, HashSet<String>>,
    /// A run the builder asked to see: its rows are read before any other earlier run's.
    reveal: Option<ThreadKey>,
    pub raw_on: bool,
    pub screen: Option<Screen>,
    screen_follow: Option<JoinHandle<()>>,
    /// A list of threads is being asked for, and whether another is wanted when it comes.
    listing: Option<bool>,
    /// The cells last asked of a live terminal, so the same size is not sent twice.
    sized: Option<(DriverId, (u16, u16))>,
}

/// How long to wait before the `tries`th try to follow a thread again: half a second, doubling, to
/// half a minute.
fn backoff(tries: u32) -> std::time::Duration {
    std::time::Duration::from_millis(500u64 << tries.saturating_sub(1).min(6))
        .min(std::time::Duration::from_secs(30))
}

impl Drop for ThreadUi {
    fn drop(&mut self) {
        for run in self.concurrent.values() {
            run.follow.abort();
        }
        if let Some(job) = &self.reading {
            job.abort();
        }
        if let Some(l) = &self.loaded {
            l.follow.abort();
        }
        if let Some(f) = &self.screen_follow {
            f.abort();
        }
    }
}

impl ThreadUi {
    pub fn open(
        client: Client,
        project: ProjectId,
        agent: AgentId,
        token: u64,
        tx: UnboundedSender<Msg>,
        handle: tokio::runtime::Handle,
    ) -> ThreadUi {
        let mut ui = ThreadUi {
            agent,
            project,
            token,
            client,
            tx,
            handle,
            infos: Vec::new(),
            listed: false,
            run: None,
            path: Vec::new(),
            loaded: None,
            concurrent: HashMap::new(),
            history: HashMap::new(),
            reading: None,
            history_error: None,
            expanded: HashMap::new(),
            reveal: None,
            raw_on: false,
            screen: None,
            screen_follow: None,
            listing: None,
            sized: None,
        };
        ui.relist();
        ui
    }

    pub fn token(&self) -> u64 {
        self.token
    }

    // ---- what is known of the agent's threads

    /// Asks the daemon for the agent's threads again, one request at a time.
    pub fn relist(&mut self) {
        if let Some(again) = &mut self.listing {
            *again = true;
            return;
        }
        self.listing = Some(false);
        let (client, tx, project, agent, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.agent,
            self.token,
        );
        self.handle.spawn(async move {
            let result = client
                .request(ListThreads {
                    project,
                    agent: Some(agent),
                    task: None,
                })
                .await
                .map(|l| l.threads);
            let _ = tx.send(Msg::Threads { token, result });
        });
    }

    pub fn threads_arrived(
        &mut self,
        result: Result<Vec<ThreadInfo>, ClientError>,
        p: &ProjectState,
        d: &DaemonState,
    ) {
        let again = self.listing.take().unwrap_or(false);
        if let Ok(threads) = result {
            self.listed = true;
            self.history.retain(|key, _| {
                let old = self.infos.iter().find(|i| &i.key == key);
                let new = threads.iter().find(|i| &i.key == key);
                new.is_some() && old == new
            });
            self.infos = threads;
            self.infos
                .sort_by_key(|info| (info.started, info.key.driver));
            self.sync(p, d);
        }
        if again {
            self.relist();
        }
    }

    /// The agent's work threads, as runs.
    pub fn runs(&self, p: &ProjectState) -> tv::Runs {
        let keep: Vec<ThreadInfo> = self
            .infos
            .iter()
            .filter(|i| tv::is_work(p, &i.key))
            .cloned()
            .collect();
        tv::runs(&keep)
    }

    /// The run the view is on: the one picked, else the current one.
    pub fn root(&self, p: &ProjectState) -> Option<ThreadKey> {
        self.run
            .clone()
            .or_else(|| self.runs(p).current().map(|t| t.key.clone()))
    }

    /// The run the view is held on while a subagent of it is open; `None` when it follows the
    /// newest.
    pub fn pinned_run(&self) -> Option<&ThreadKey> {
        self.run.as_ref()
    }

    /// The thread shown: the last subagent opened, else the run.
    pub fn shown_key(&self, p: &ProjectState) -> Option<ThreadKey> {
        self.path.last().cloned().or_else(|| self.root(p))
    }

    pub fn info(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.infos.iter().find(|i| &i.key == key)
    }

    /// The thread shown, as rows have arrived of it.
    pub fn prior_view(&self, key: &ThreadKey) -> Option<&View> {
        self.concurrent
            .get(key)
            .map(|l| &l.view)
            .or_else(|| self.history.get(key))
    }

    pub fn view(&self) -> Option<&View> {
        self.loaded.as_ref().map(|l| &l.view)
    }

    /// Follows the thread that should be shown, if it is not the one followed.
    pub fn sync(&mut self, p: &ProjectState, d: &DaemonState) {
        // Until the agent's threads have been listed once, a run picked is not known to be gone.
        if let Some(run) = &self.run
            && self.listed
            && self.info(run).is_none()
        {
            self.run = None;
            self.path.clear();
        }
        let root = self.root(p);
        if self.path.first().is_some_and(|k| Some(k.parent()) != root) {
            self.path.clear();
        }
        let want = self.shown_key(p);
        if self.loaded.as_ref().map(|l| &l.key) != want.as_ref() {
            self.load(want);
        }
        if self.path.is_empty() {
            let active = self.runs(p).active;
            // A run that is no longer going keeps its rows, and its follow ends with it.
            let ended: Vec<ThreadKey> = self
                .concurrent
                .keys()
                .filter(|key| !active.iter().any(|run| &run.key == *key))
                .cloned()
                .collect();
            for key in ended {
                if let Some(done) = self.concurrent.remove(&key) {
                    done.follow.abort();
                    self.history.insert(key, done.view);
                }
            }
            for run in active {
                if !self.loaded.as_ref().is_some_and(|l| l.key == run.key)
                    && !self.concurrent.contains_key(&run.key)
                {
                    let live = self.follow(run.key.clone());
                    self.concurrent.insert(run.key, live);
                }
            }
        }
        if self.raw_on {
            self.ensure_screen(p, d);
        }
    }

    fn load(&mut self, key: Option<ThreadKey>) {
        // The run that was followed keeps its rows where the thread of every run is read from.
        if let Some(old) = self.loaded.take() {
            old.follow.abort();
            if !old.key.is_child() && !old.view.blocks.is_empty() {
                self.history.insert(old.key, old.view);
            }
        }
        let Some(key) = key else { return };
        self.loaded = Some(
            self.concurrent
                .remove(&key)
                .unwrap_or_else(|| self.follow(key)),
        );
    }

    fn follow(&self, key: ThreadKey) -> Loaded {
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        let followed = key.clone();
        // The follow is kept up: a subscription the daemon refuses, or one that ends, is opened
        // again from where the rows reached, after a wait that grows, and the page says so.
        let follow = self.handle.spawn(async move {
            let mut after = Cursor::default();
            let mut tries = 0u32;
            loop {
                let why = match client.follow_thread(project, followed.clone(), after).await {
                    Ok(mut stream) => {
                        tries = 0;
                        let msg = Msg::ThreadFollow {
                            token,
                            key: followed.clone(),
                            notice: None,
                        };
                        if tx.send(msg).is_err() {
                            return;
                        }
                        while let Some((cursor, row)) = stream.next().await {
                            after = cursor;
                            let msg = Msg::ThreadRow {
                                token,
                                key: followed.clone(),
                                row,
                            };
                            if tx.send(msg).is_err() {
                                return;
                            }
                        }
                        "its subscription ended".to_owned()
                    }
                    Err(e) => e.to_string(),
                };
                tries += 1;
                let msg = Msg::ThreadFollow {
                    token,
                    key: followed.clone(),
                    notice: Some(why),
                };
                if tx.send(msg).is_err() {
                    return;
                }
                tokio::time::sleep(backoff(tries)).await;
            }
        });
        Loaded {
            key,
            view: View::default(),
            notice: None,
            follow,
        }
    }

    /// Says whether the thread is being followed, or why it is not.
    pub fn following(&mut self, key: &ThreadKey, notice: Option<String>) {
        if let Some(loaded) = self
            .loaded
            .as_mut()
            .filter(|l| &l.key == key)
            .or_else(|| self.concurrent.get_mut(key))
        {
            loaded.notice = notice;
        }
    }

    /// Why the thread shown is not being followed now, while it is opened again.
    pub fn follow_notice(&self) -> Option<&str> {
        self.loaded.as_ref().and_then(|l| l.notice.as_deref())
    }

    /// Where the open rows of a thread are kept: per subagent, and for the agent's runs together.
    fn fold_bucket(key: &ThreadKey) -> Option<ThreadKey> {
        key.is_child().then(|| key.clone())
    }

    /// Whether the row `key` of the thread shown is open.
    pub fn is_open(&self, key: &str) -> bool {
        self.loaded
            .as_ref()
            .and_then(|l| self.expanded.get(&Self::fold_bucket(&l.key)))
            .is_some_and(|open| open.contains(key))
    }

    /// Every thread of the agent known.
    pub fn infos(&self) -> &[ThreadInfo] {
        &self.infos
    }

    pub fn row(&mut self, key: &ThreadKey, row: Row) {
        let Some(loaded) = self
            .loaded
            .as_mut()
            .filter(|l| &l.key == key)
            .or_else(|| self.concurrent.get_mut(key))
        else {
            return;
        };
        // What changes how a thread stands is told to the list of threads.
        let stands = matches!(
            &row.item,
            RowItem::Entry {
                item: Entry::Subagent { .. } | Entry::TurnEnded { .. } | Entry::TurnStarted
            }
        );
        loaded.view.push(row);
        if stands {
            self.relist();
        }
    }

    // ---- what the builder does

    /// Brings a run picked by the builder, such as from a task's runs, into the thread: its rows
    /// are read first and the view is held on it, its raw terminal being the one shown, until the
    /// builder goes to the newest with End.
    pub fn pick_run(&mut self, key: ThreadKey, p: &ProjectState, d: &DaemonState) {
        self.run = Some(key.clone());
        self.path.clear();
        self.reveal = Some(key);
        self.sync(p, d);
        self.read_older(p);
    }

    /// Follows the newest run again, as when the builder is back at the foot of the thread.
    pub fn follow_newest(&mut self, p: &ProjectState, d: &DaemonState) {
        if self.path.is_empty() && self.run.take().is_some() {
            self.sync(p, d);
        }
    }

    pub fn read_older(&mut self, project: &ProjectState) {
        if self.raw_on || !self.path.is_empty() || self.reading.is_some() {
            return;
        }
        let current = self.root(project);
        let unread = |i: &&ThreadInfo| {
            !i.key.is_child()
                && tv::is_work(project, &i.key)
                && Some(&i.key) != current.as_ref()
                && !self.history.contains_key(&i.key)
                && !self.concurrent.contains_key(&i.key)
        };
        // A run the builder asked to see comes before the next older one.
        let key = self
            .infos
            .iter()
            .filter(&unread)
            .find(|i| self.reveal.as_ref() == Some(&i.key))
            .or_else(|| self.infos.iter().rev().find(&unread))
            .map(|i| i.key.clone());
        let Some(key) = key else { return };
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        self.reading = Some(self.handle.spawn(async move {
            let result = tv::read_run(&client, project, &key).await;
            let _ = tx.send(Msg::OlderRun { token, key, result });
        }));
    }

    pub fn older_arrived(&mut self, key: ThreadKey, result: Result<View, ClientError>) {
        self.reading = None;
        self.history_error = None;
        match result {
            Ok(view) => {
                self.history.insert(key, view);
            }
            Err(error) => self.history_error = Some(error.to_string()),
        }
    }

    /// Opens the thread of the subagent a call started, with the way back to this one.
    pub fn open_child(&mut self, call: &str, p: &ProjectState, d: &DaemonState) {
        let Some(parent) = self
            .infos
            .iter()
            .find(|i| !i.key.is_child() && call.starts_with(&format!("{}:subagent:", i.key)))
            .map(|i| i.key.clone())
            .or_else(|| self.shown_key(p))
        else {
            return;
        };
        if parent.is_child() {
            return;
        }
        let call = call
            .strip_prefix(&format!("{parent}:subagent:"))
            .unwrap_or(call);
        let key = parent.child(call.to_owned());
        // The run stays what it is while the child is open, even while the view follows the
        // current run: another run starting must not move the view out from under it.
        self.run = Some(parent);
        self.path.push(key);
        self.sync(p, d);
    }

    /// Goes back to the thread that started the one shown. Returns whether there was one.
    pub fn back(&mut self, p: &ProjectState, d: &DaemonState) -> bool {
        if self.path.pop().is_none() {
            return false;
        }
        // Opening a subagent held the run it came from; back on the run, the view follows the
        // current one again, so a later run is not hidden behind the one that was left.
        if self.path.is_empty() {
            self.run = None;
        }
        self.sync(p, d);
        true
    }

    pub fn toggle(&mut self, key: &str) {
        let Some(thread) = self.loaded.as_ref().map(|l| l.key.clone()) else {
            return;
        };
        let open = self.expanded.entry(Self::fold_bucket(&thread)).or_default();
        if !open.remove(key) {
            open.insert(key.to_owned());
        }
    }

    /// Shows or hides the raw terminal of the run shown.
    pub fn toggle_raw(&mut self, p: &ProjectState, d: &DaemonState) {
        self.raw_on = !self.raw_on;
        if self.raw_on {
            self.ensure_screen(p, d);
        }
    }

    /// Whether the run the view is on has a terminal to show.
    pub fn has_terminal(&self, p: &ProjectState) -> bool {
        self.root(p)
            .and_then(|k| self.info(&k))
            .is_some_and(|i| i.terminal)
    }

    // ---- the raw terminal

    fn ensure_screen(&mut self, p: &ProjectState, d: &DaemonState) {
        let Some(root) = self.root(p) else {
            self.screen = None;
            return;
        };
        if self
            .screen
            .as_ref()
            .is_some_and(|s| s.driver == root.driver)
        {
            return;
        }
        if let Some(f) = self.screen_follow.take() {
            f.abort();
        }
        self.screen = None;
        let Some(info) = self.info(&root) else { return };
        if !info.terminal {
            return;
        }
        let chrome = info
            .harness
            .and_then(|h| d.harness(h))
            .and_then(|h| Chrome::of(&h.kind));
        let (rows, cols) = DEFAULT_SIZE;
        let driver = root.driver;
        self.screen = Some(Screen {
            driver,
            parser: vt100::Parser::new(rows, cols, 0),
            chrome,
            state: ScreenState::Opening,
        });
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        self.screen_follow = Some(self.handle.spawn(async move {
            let mut stream = match client.follow_terminal(project, driver, None).await {
                Ok(s) => s,
                Err(e) => {
                    let no_terminal =
                        matches!(&e, ClientError::Rpc(r) if r.code == ErrorCode::NotFound);
                    let _ = tx.send(Msg::TerminalRefused {
                        token,
                        driver,
                        no_terminal,
                        error: e.to_string(),
                    });
                    return;
                }
            };
            let _ = tx.send(Msg::TerminalOpened { token, driver });
            while let Some((_, chunk)) = stream.next().await {
                if tx
                    .send(Msg::Chunk {
                        token,
                        driver,
                        chunk,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    pub fn terminal_opened(&mut self, driver: DriverId) {
        if let Some(s) = self.screen.as_mut().filter(|s| s.driver == driver) {
            s.state = ScreenState::Following;
        }
    }

    pub fn chunk(&mut self, driver: DriverId, chunk: Chunk) {
        let Some(s) = self.screen.as_mut().filter(|s| s.driver == driver) else {
            return;
        };
        match chunk.what {
            ChunkKind::Resize { cols, rows } => s.parser.set_size(rows, cols),
            ChunkKind::Output { bytes } => s.parser.process(&bytes.0),
        }
    }

    /// The daemon will not show this driver's terminal.
    pub fn terminal_refused(&mut self, driver: DriverId, no_terminal: bool, error: &str) {
        let line = if no_terminal {
            "This run has no terminal to show.".to_owned()
        } else {
            format!("The terminal could not be followed ({error}).")
        };
        if let Some(s) = self.screen.as_mut().filter(|s| s.driver == driver) {
            s.state = ScreenState::Refused(line);
        }
    }

    /// Asks a live terminal driver's program to draw at the page's size, with its box's rows
    /// under it, once per size.
    pub fn resize(&mut self, p: &ProjectState, cols: u16, rows: u16) {
        if !self.raw_on {
            return;
        }
        let (min, max) = (
            x100_proto::ResizeTerminal::MIN,
            x100_proto::ResizeTerminal::MAX,
        );
        let Some(s) = self
            .screen
            .as_ref()
            .filter(|s| p.driver(s.driver).is_some_and(|d| d.state.is_live()))
        else {
            return;
        };
        let (driver, cols, rows) = (
            s.driver,
            cols.clamp(min.0, max.0),
            s.rows_for(rows).clamp(min.1, max.1),
        );
        if self.sized == Some((driver, (cols, rows))) {
            return;
        }
        self.sized = Some((driver, (cols, rows)));
        let (client, project) = (self.client.clone(), self.project);
        // A refusal, the driver having ended meanwhile, leaves the screen as it last drew.
        self.handle.spawn(async move {
            let _ = client.resize_terminal(project, driver, cols, rows).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real `claude` terminal recorded at 120 by 40, replayed in the order the program wrote it.
    #[test]
    fn a_recorded_terminal_becomes_the_screen_rows() {
        let raw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../x100-app/tests/data/claude.raw"
        ))
        .expect("the recording");
        let mut screen = Screen {
            driver: DriverId::from_u128(1),
            parser: vt100::Parser::new(40, 120, 0),
            chrome: Some(Chrome::ClaudeCode),
            state: ScreenState::Following,
        };
        screen.parser.process(&raw);
        let rows = screen.rows();
        assert_eq!(rows.len(), 40);
        // The program ends by leaving its full-screen mode and saying how to resume.
        assert!(rows.iter().any(|r| r.contains("Resume this session with:")));
        assert!(rows.iter().any(|r| r.contains("claude --resume ")));
    }

    /// A real program's terminal as the daemon recorded it, each resize included: Claude Code
    /// 2.1.325 or Codex 0.167.1 on the fake provider, ending at 70x20 with its box at the bottom.
    fn recorded(program: &str, chrome: Option<Chrome>) -> Screen {
        let path = format!(
            "{}/../x100-client/tests/data/screens/{program}-ended-70x20.jsonl",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut screen = Screen {
            driver: DriverId::from_u128(1),
            parser: vt100::Parser::new(40, 100, 0),
            chrome,
            state: ScreenState::Following,
        };
        for line in std::fs::read_to_string(path).expect("a recording").lines() {
            let chunk: Chunk = serde_json::from_str(line).expect("a chunk");
            match chunk.what {
                ChunkKind::Resize { cols, rows } => screen.parser.set_size(rows, cols),
                ChunkKind::Output { bytes } => screen.parser.process(&bytes.0),
            }
        }
        screen
    }

    #[test]
    fn a_programs_input_box_is_not_shown_and_its_rows_are_asked_for_on_top_of_the_page() {
        for (program, chrome, hint) in [
            ("claude", Chrome::ClaudeCode, "paste again to expand"),
            ("codex", Chrome::Codex, "for shortcuts"),
        ] {
            let screen = recorded(program, Some(chrome));
            let whole = screen.screen_rows();
            assert_eq!(whole.len(), 20, "{program}");
            assert!(whole.iter().any(|r| r.contains(hint)), "{program}");
            let rows = screen.rows();
            assert_eq!(rows, whole[..15], "{program}");
            assert!(!rows.iter().any(|r| r.contains(hint)), "{program}");
            assert_eq!(screen.rows_for(30), 35, "{program}");

            // Without a known layout, the whole screen shows and the page's size is asked.
            let unknown = recorded(program, None);
            assert_eq!(unknown.rows(), whole, "{program}");
            assert_eq!(unknown.rows_for(30), 30, "{program}");
        }
    }
}
