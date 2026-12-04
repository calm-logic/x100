//! An agent's work as a thread: what its driver was given, said and thought, each call with its
//! result, the subagents it started, and what x100 did about its actions, in the order they
//! happened.
//!
//! **Decided by the owner, 2026-12-03:** threads, in the manner of T3 Code, rather than a
//! terminal, for agents and subagents. The assistant's words are plain blocks. The work between
//! them folds into one summary row, collapsed until opened, with a row for each call that opens
//! to its input and output. Thinking is a row of its own. A subagent is a card that opens its own
//! thread, with a way back to the thread that started it. The foot says what the thread waits on.
//!
//! The pane shows one thread at a time: the agent's current run, any other run it is in (an agent
//! may serve two tasks at once, each in a driver of its own), an earlier one, or a subagent's
//! under one of them. The raw terminal of a terminal driver is behind a toggle: a prompt that no
//! row of the session holds is there and nowhere else.

use std::collections::{HashMap, HashSet};

use gpui::{Context, Entity, FollowMode, ListState, Subscription, Task, prelude::*};
use x100_client::Change;
use x100_client::chrome::Chrome;
use x100_client::thread_view::{
    self as tv, Item, Shown, call_input, call_line, call_output, first_line,
};
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, ProjectId};
use x100_core::thread::{Cursor, Row, RowItem, ThreadInfo, ThreadKey, View};
use x100_core::transcript::Item as Entry;
use x100_proto::ListThreads;

mod draw;

use super::raw::{self, Raw, RawShown, RawState};
use crate::markdown::Markdown;
use crate::session::{Session, SessionEvent};
use crate::term::{Sizing, TerminalView};

/// How much of a call's input or output a row opens to.
const OPEN_CHARS: usize = 6_000;

/// How long to wait before the `tries`th try to follow a thread again: half a second, doubling, to
/// half a minute.
fn backoff(tries: u32) -> std::time::Duration {
    std::time::Duration::from_millis(500u64 << tries.saturating_sub(1).min(6))
        .min(std::time::Duration::from_secs(30))
}

/// The thread being shown, and what has arrived of it.
struct Loaded {
    key: ThreadKey,
    view: View,
    /// Why the thread is not being followed now, while the follow is being opened again.
    notice: Option<String>,
    _follow: Task<()>,
}

/// An item as it was last laid out: when it or what is open in it changes, it is laid out again.
#[derive(PartialEq)]
struct Drawn {
    shown: Shown,
    open: Vec<String>,
}

/// What the thread shows, as tests read it: one line per item, and what an opened row holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemShown {
    pub kind: &'static str,
    pub text: String,
    /// What is under a row opened: a summary row's calls, a call's input and output.
    pub open: Vec<String>,
}

pub struct ThreadPane {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    /// Every thread of the agent known, its subagents' too.
    infos: Vec<ThreadInfo>,
    /// The agent's threads have been listed at least once.
    listed: bool,
    /// The run picked, `None` while the pane follows the current one.
    run: Option<ThreadKey>,
    /// The subagents opened one under another, from the run: the last is the thread shown.
    path: Vec<ThreadKey>,
    history: HashMap<ThreadKey, View>,
    reading: Option<Task<()>>,
    history_error: Option<String>,
    loaded: Option<Loaded>,
    concurrent: HashMap<ThreadKey, Loaded>,
    /// A run the builder asked to see: the thread scrolls to its first row once it is read.
    reveal: Option<ThreadKey>,
    dirty: bool,
    chat: Option<(
        Entity<crate::chat::Composer>,
        gpui::WeakEntity<crate::tabs::MainPanel>,
    )>,
    /// What is open, by thread: a row opened in one subagent's thread is not opened in another,
    /// and is where it was left when its thread is shown again. The agent's own runs are one
    /// thread, whose row keys already name their run, so what is open in one stays open when
    /// another run starts.
    expanded: HashMap<Option<ThreadKey>, HashSet<String>>,
    drawn: Vec<Drawn>,
    /// The parse of each message of the thread shown, by item key, with the text it was made from.
    markdown: HashMap<String, (String, Markdown)>,
    list: ListState,
    raw_on: bool,
    raw: Option<Raw>,
    raw_scroll: gpui::ScrollHandle,
    /// A list of threads is being asked for, and whether another is wanted when it comes.
    listing: Option<bool>,
    renders: usize,
    _subscription: Subscription,
}

impl ThreadPane {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, move |this, _, event, cx| {
            let team = match event {
                SessionEvent::Changed(Change::Project {
                    project: p,
                    changes,
                }) => *p == this.project && changes.parts.contains(&ProjectPart::Team),
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if matches!(event, SessionEvent::Changed(Change::Reset))
                || matches!(event,SessionEvent::Changed(Change::Project{project,..}) if *project == this.project) {
                this.dirty = true;
                cx.notify();
            }
            if team {
                this.relist(cx);
            }
        });
        let list = crate::thread::new_list();
        list.set_scroll_handler(cx.listener(|this, e: &gpui::ListScrollEvent, _, cx| {
            if e.visible_range.start == 0 {
                this.history_error = None;
                this.read_older(cx);
            }
            // Back at the foot after a run was picked: the pane follows the newest run again.
            if e.is_following_tail && this.reveal.is_none() && this.run.is_some() {
                this.follow_newest(cx);
            }
        }));
        let mut pane = Self {
            session,
            project,
            agent,
            infos: Vec::new(),
            listed: false,
            run: None,
            path: Vec::new(),
            history: HashMap::new(),
            reading: None,
            history_error: None,
            loaded: None,
            concurrent: HashMap::new(),
            reveal: None,
            chat: None,
            dirty: true,
            expanded: HashMap::new(),
            drawn: Vec::new(),
            markdown: HashMap::new(),
            list,
            raw_on: false,
            raw: None,
            raw_scroll: gpui::ScrollHandle::new(),
            listing: None,
            renders: 0,
            _subscription: subscription,
        };
        pane.relist(cx);
        pane
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    // ---- what is known of the agent's threads

    /// Asks the daemon for the agent's threads again, one request at a time.
    fn relist(&mut self, cx: &mut Context<Self>) {
        if let Some(again) = &mut self.listing {
            *again = true;
            return;
        }
        self.listing = Some(false);
        let client = self.session.read(cx).client().clone();
        let (project, agent) = (self.project, self.agent);
        cx.spawn(async move |this, cx| {
            let listed = client
                .request(ListThreads {
                    project,
                    agent: Some(agent),
                    task: None,
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let again = t.listing.take().unwrap_or(false);
                if let Ok(list) = listed {
                    t.listed = true;
                    t.history.retain(|key, _| {
                        let old = t.infos.iter().find(|i| &i.key == key);
                        let new = list.threads.iter().find(|i| &i.key == key);
                        new.is_some() && old == new
                    });
                    t.dirty = true;
                    t.infos = list.threads;
                    t.infos.sort_by_key(|info| (info.started, info.key.driver));
                    t.sync(cx);
                }
                if again {
                    t.relist(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The agent's work threads, as runs.
    fn runs(&self, cx: &gpui::App) -> tv::Runs {
        let keep: Vec<ThreadInfo> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                self.infos
                    .iter()
                    .filter(|i| tv::is_work(p, &i.key))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        tv::runs(&keep)
    }

    /// The run the pane is on: the one picked, else the current one.
    fn root(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.run
            .clone()
            .or_else(|| self.runs(cx).current().map(|t| t.key.clone()))
    }

    /// The run the pane is held on while a subagent of it is open; `None` when it follows the
    /// newest.
    pub fn pinned_run(&self) -> Option<ThreadKey> {
        self.run.clone()
    }

    /// The thread shown: the last subagent opened, else the run.
    pub fn shown_key(&self, cx: &gpui::App) -> Option<ThreadKey> {
        self.path.last().cloned().or_else(|| self.root(cx))
    }

    fn info(&self, key: &ThreadKey) -> Option<&ThreadInfo> {
        self.infos.iter().find(|i| &i.key == key)
    }

    /// Follows the thread that should be shown, if it is not the one followed.
    fn sync(&mut self, cx: &mut Context<Self>) {
        // A run that went away, or that was never an agent's own, is not kept. Until the agent's
        // threads have been listed once, one picked is not known to be gone.
        if let Some(run) = &self.run
            && self.listed
            && self.info(run).is_none()
        {
            self.run = None;
            self.path.clear();
        }
        // A path follows its run: opened under another run, it is not the thread to be shown.
        let root = self.root(cx);
        if self.path.first().is_some_and(|k| Some(k.parent()) != root) {
            self.path.clear();
        }
        let want = self.shown_key(cx);
        if self.loaded.as_ref().map(|l| &l.key) != want.as_ref() {
            self.load(want, cx);
        }
        // The raw terminal is the shown run's: a thread of a subagent has none.
        if self.path.is_empty() {
            let active = self.runs(cx).active;
            // A run that is no longer going keeps its rows, and its follow ends with it.
            let ended: Vec<ThreadKey> = self
                .concurrent
                .keys()
                .filter(|key| !active.iter().any(|run| &run.key == *key))
                .cloned()
                .collect();
            for key in ended {
                if let Some(done) = self.concurrent.remove(&key) {
                    self.history.insert(key, done.view);
                    self.dirty = true;
                }
            }
            for run in active {
                if !self.loaded.as_ref().is_some_and(|l| l.key == run.key)
                    && !self.concurrent.contains_key(&run.key)
                {
                    let live = self.follow(run.key.clone(), cx);
                    self.concurrent.insert(run.key, live);
                }
            }
        }
        if self.raw_on {
            self.ensure_raw(cx);
        }
    }

    fn load(&mut self, key: Option<ThreadKey>, cx: &mut Context<Self>) {
        self.dirty = true;
        // The run that was followed keeps its rows where the thread of every run is read from.
        if let Some(old) = self.loaded.take()
            && !old.key.is_child()
            && !old.view.blocks.is_empty()
        {
            self.history.insert(old.key, old.view);
        }
        self.drawn.clear();
        // The parses were made of the last thread's messages.
        self.markdown.clear();
        self.list.reset(0);
        self.list.set_follow_mode(FollowMode::Tail);
        let Some(key) = key else {
            cx.notify();
            return;
        };
        self.loaded = Some(
            self.concurrent
                .remove(&key)
                .unwrap_or_else(|| self.follow(key, cx)),
        );
        cx.notify();
    }

    fn follow(&self, key: ThreadKey, cx: &mut Context<Self>) -> Loaded {
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        let followed = key.clone();
        // The follow is kept up: a subscription the daemon refuses, or one that ends, is opened
        // again from where the rows reached, after a wait that grows, and the pane says so meanwhile.
        let follow = cx.spawn(async move |this, cx| {
            let mut after = Cursor::default();
            let mut tries = 0u32;
            loop {
                let why = match client.follow_thread(project, followed.clone(), after).await {
                    Ok(mut stream) => {
                        tries = 0;
                        if this
                            .update(cx, |t, cx| t.following(&followed, None, cx))
                            .is_err()
                        {
                            return;
                        }
                        let mut batch = Vec::new();
                        while stream.next_batch(&mut batch).await > 0 {
                            if let Some((cursor, _)) = batch.last() {
                                after = *cursor;
                            }
                            if this
                                .update(cx, |t, cx| {
                                    t.rows(&followed, batch.drain(..).map(|(_, row)| row), cx)
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                        "its subscription ended".to_owned()
                    }
                    Err(e) => e.to_string(),
                };
                tries += 1;
                let why = Some(why);
                if this
                    .update(cx, |t, cx| t.following(&followed, why, cx))
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(backoff(tries)).await;
            }
        });
        Loaded {
            key,
            view: View::default(),

            notice: None,
            _follow: follow,
        }
    }

    /// Says whether the thread is being followed, or why it is not.
    fn following(&mut self, key: &ThreadKey, notice: Option<String>, cx: &mut Context<Self>) {
        if let Some(loaded) = self
            .loaded
            .as_mut()
            .filter(|l| &l.key == key)
            .or_else(|| self.concurrent.get_mut(key))
            && loaded.notice != notice
        {
            loaded.notice = notice;
            cx.notify();
        }
    }

    /// Why the thread shown is not being followed now, while it is opened again.
    pub fn follow_notice(&self) -> Option<String> {
        self.loaded.as_ref().and_then(|l| l.notice.clone())
    }

    /// Where the open rows of a thread are kept: per subagent, and for the agent's runs together.
    fn fold_bucket(key: &ThreadKey) -> Option<ThreadKey> {
        key.is_child().then(|| key.clone())
    }

    /// Whether the row `key` of the thread shown is open.
    fn is_open(&self, key: &str) -> bool {
        self.loaded
            .as_ref()
            .and_then(|l| self.expanded.get(&Self::fold_bucket(&l.key)))
            .is_some_and(|open| open.contains(key))
    }

    fn rows(&mut self, key: &ThreadKey, rows: impl Iterator<Item = Row>, cx: &mut Context<Self>) {
        let Some(loaded) = self
            .loaded
            .as_mut()
            .filter(|l| &l.key == key)
            .or_else(|| self.concurrent.get_mut(key))
        else {
            return;
        };
        // What changes how a thread stands is told to the list of threads.
        let mut stands = false;
        for row in rows {
            stands |= matches!(
                &row.item,
                RowItem::Entry {
                    item: Entry::Subagent { .. } | Entry::TurnEnded { .. } | Entry::TurnStarted
                }
            );
            loaded.view.push(row);
        }
        self.dirty = true;
        if stands {
            self.relist(cx);
        }
        cx.notify();
    }

    // ---- what the builder does

    /// Brings a run of the agent into view, picked by the builder, such as from a task's runs: the
    /// thread scrolls to its first row, and the pane is held on it (its raw terminal is the one
    /// shown) until the builder is back at the newest, by the way back to it or by scrolling there.
    pub fn pick_run(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        self.run = Some(key.clone());
        self.path.clear();
        self.reveal = Some(key);
        self.sync(cx);
        self.read_older(cx);
        self.dirty = true;
        cx.notify();
    }

    /// Follows the newest run again, as when the builder is back at the foot of the thread.
    pub fn follow_newest(&mut self, cx: &mut Context<Self>) {
        if self.path.is_empty() && self.run.take().is_some() {
            self.sync(cx);
        }
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    fn open_child_from(&mut self, index: usize, call: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.drawn.get(index)
            && let Some(info) = self
                .infos
                .iter()
                .find(|info| row.shown.key.starts_with(&format!("{}:", info.key)))
        {
            self.run = Some(info.key.clone());
        }
        self.open_child(call, cx);
    }

    /// Opens the thread of the subagent a call started, with the way back to this one.
    pub fn open_child(&mut self, call: &str, cx: &mut Context<Self>) {
        let Some(parent) = self.shown_key(cx) else {
            return;
        };
        if parent.is_child() {
            return;
        }
        let key = parent.child(call.to_owned());
        // The root stays what it is while the child is open, even while the pane follows the
        // current run: another run starting must not move the pane out from under it.
        self.run.get_or_insert_with(|| parent.clone());
        self.path.push(key);
        self.sync(cx);
        cx.notify();
    }

    /// Goes back to the thread that started the one shown. Returns whether there was one.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.path.pop().is_none() {
            return false;
        }
        self.unpin_at_the_run();
        self.sync(cx);
        cx.notify();
        true
    }

    /// Goes back to the `depth`th thread of the path, 0 being the run.
    pub fn go_to(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.path.truncate(depth);
        self.unpin_at_the_run();
        self.sync(cx);
        cx.notify();
    }

    /// Opening a subagent held the run it came from; back on the run, the pane follows the
    /// current one again, so a later run is not hidden behind the one that was left.
    fn unpin_at_the_run(&mut self) {
        if self.path.is_empty() {
            self.run = None;
        }
    }

    pub fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(thread) = self.loaded.as_ref().map(|l| l.key.clone()) else {
            return;
        };
        self.dirty = true;
        let open = self.expanded.entry(Self::fold_bucket(&thread)).or_default();
        if !open.remove(key) {
            open.insert(key.to_owned());
        }
        cx.notify();
    }

    fn read_older(&mut self, cx: &mut Context<Self>) {
        if !self.path.is_empty() || self.reading.is_some() || self.history_error.is_some() {
            return;
        }
        let Some(root) = self.root(cx) else { return };
        let runs = self.runs(cx);
        let next = runs
            .active
            .iter()
            .chain(&runs.earlier)
            .filter(|info| {
                info.key != root
                    && !self.history.contains_key(&info.key)
                    && !self.concurrent.contains_key(&info.key)
            })
            // A run the builder asked to see comes before the next older one.
            .max_by_key(|info| {
                (
                    self.reveal.as_ref() == Some(&info.key),
                    info.started,
                    info.key.driver,
                )
            });
        let Some(info) = next else { return };
        let key = info.key.clone();
        let project = self.project;
        let client = self.session.read(cx).client().clone();
        self.reading = Some(cx.spawn(async move |this, cx| {
            let result = tv::read_run(&client, project, &key).await;
            let _ = this.update(cx, |pane, cx| {
                pane.reading = None;
                match result {
                    Ok(view) => {
                        pane.history.insert(key, view);
                    }
                    Err(err) => pane.history_error = Some(err.to_string()),
                }
                pane.dirty = true;
                cx.notify();
            });
        }));
    }

    /// Shows or hides the raw terminal of the run shown.
    pub fn set_raw(&mut self, on: bool, cx: &mut Context<Self>) {
        self.raw_on = on;
        if on {
            self.ensure_raw(cx);
        }
        cx.notify();
    }

    pub fn raw_on(&self) -> bool {
        self.raw_on
    }

    /// Whether the run the pane is on has a terminal to show.
    pub fn has_terminal(&self, cx: &gpui::App) -> bool {
        self.root(cx)
            .and_then(|k| self.info(&k))
            .is_some_and(|i| i.terminal)
    }

    fn ensure_raw(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.raw = None;
            return;
        };
        if self.raw.as_ref().is_some_and(|r| r.driver == root.driver) {
            return;
        }
        self.raw = None;
        if !self.info(&root).is_some_and(|i| i.terminal) {
            return;
        }
        let driver = root.driver;
        let chrome = self
            .info(&root)
            .and_then(|i| i.harness)
            .and_then(|h| {
                self.session.read(cx).project(self.project, |_, d| {
                    d.harness(h).and_then(|h| Chrome::of(&h.kind))
                })
            })
            .flatten();
        let (cols, rows) = raw::DEFAULT_SIZE;
        let view = cx.new(|cx| TerminalView::new(Sizing::Recorded(chrome), cols, rows, cx));
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        let follow = {
            let (client, view) = (client.clone(), view.downgrade());
            cx.spawn(async move |this, cx| {
                let mut stream = match client.follow_terminal(project, driver, None).await {
                    Ok(stream) => stream,
                    Err(e) => {
                        let _ = this.update(cx, |t, cx| {
                            if let Some(r) = t.raw.as_mut().filter(|r| r.driver == driver) {
                                r.state = RawState::Refused(raw::refusal(&e));
                            }
                            cx.notify();
                        });
                        return;
                    }
                };
                let _ = this.update(cx, |t, cx| {
                    if let Some(r) = t.raw.as_mut().filter(|r| r.driver == driver) {
                        r.state = RawState::Following;
                    }
                    cx.notify();
                });
                while let Some((_, chunk)) = stream.next().await {
                    if view.update(cx, |v, cx| raw::feed(v, chunk, cx)).is_err() {
                        return;
                    }
                }
            })
        };
        // A live driver's program is asked to draw at the pane's size; one that has ended is
        // left at the size it last drew at.
        let pane = cx.subscribe(&view, move |this, _, cells: &crate::term::PaneCells, cx| {
            let live = this
                .session
                .read(cx)
                .project(this.project, |p, _| {
                    p.driver(driver).is_some_and(|d| d.state.is_live())
                })
                .unwrap_or(false);
            if !live {
                return;
            }
            let (min, max) = (
                x100_proto::ResizeTerminal::MIN,
                x100_proto::ResizeTerminal::MAX,
            );
            let (cols, rows) = (
                cells.cols.clamp(min.0, max.0),
                cells.rows.clamp(min.1, max.1),
            );
            let client = this.session.read(cx).client().clone();
            cx.background_spawn(async move {
                let _ = client.resize_terminal(project, driver, cols, rows).await;
            })
            .detach();
        });
        self.raw = Some(Raw {
            driver,
            view,
            state: RawState::Opening,
            _follow: follow,
            _pane: pane,
        });
    }

    // ---- what is laid out

    /// Lays out what arrived since the last frame: only from the first item that differs, so
    /// what is on view stays where it is.
    pub fn for_chat(
        &mut self,
        composer: Entity<crate::chat::Composer>,
        main: gpui::WeakEntity<crate::tabs::MainPanel>,
    ) {
        self.chat = Some((composer, main));
        self.dirty = true;
    }

    fn rebuild(&mut self, cx: &gpui::App) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let rows = self
            .session
            .read(cx)
            .project(self.project, |project, _| {
                if let Some(loaded) = &self.loaded
                    && loaded.key.is_child()
                {
                    return tv::items(&loaded.view);
                }
                let mut older_unread = false;
                let items = self
                    .infos
                    .iter()
                    .filter_map(|info| {
                        let view = self
                            .loaded
                            .as_ref()
                            .filter(|l| l.key == info.key)
                            .map(|l| &l.view)
                            .or_else(|| self.concurrent.get(&info.key).map(|l| &l.view))
                            .or_else(|| self.history.get(&info.key));
                        older_unread |= view.is_none()
                            && !info.key.is_child()
                            && tv::is_work(project, &info.key);
                        Some(tv::run_items(project, info, view?))
                    })
                    .flatten()
                    .collect();
                tv::with_posts_from(
                    items,
                    project,
                    self.agent,
                    self.chat.is_some(),
                    older_unread,
                )
            })
            .unwrap_or_default();
        self.relayout(rows);
        if let Some(key) = self.reveal.clone() {
            let prefix = format!("{key}:");
            if let Some(ix) = self
                .drawn
                .iter()
                .position(|d| d.shown.key.starts_with(&prefix))
            {
                self.list.set_follow_mode(FollowMode::Normal);
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: ix,
                    offset_in_item: gpui::px(0.),
                });
                self.reveal = None;
            }
        }
    }

    fn relayout(&mut self, rows: Vec<Shown>) {
        let open_in = |s: &Shown| -> Vec<String> {
            let mut keys: Vec<String> = Vec::new();
            if self.is_open(&s.key) {
                keys.push(s.key.clone());
            }
            if let Item::Work(w) = &s.item {
                keys.extend(
                    w.tools
                        .iter()
                        .map(|t| format!("{}:call:{}", s.key, t.call))
                        .filter(|k| self.is_open(k)),
                );
            }
            keys
        };
        let next: Vec<Drawn> = rows
            .iter()
            .map(|s| Drawn {
                shown: s.clone(),
                open: open_in(s),
            })
            .collect();
        let same = self
            .drawn
            .iter()
            .zip(&next)
            .take_while(|(a, b)| a == b)
            .count();
        if same < self.drawn.len() || next.len() != self.drawn.len() {
            let suffix = self.drawn[same..]
                .iter()
                .rev()
                .zip(next[same..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            self.list
                .splice(same..self.drawn.len() - suffix, next.len() - same - suffix);
        }
        self.drawn = next;
    }

    /// The parse of a message, made again when its text is not the one it was made of.
    fn markdown(&mut self, key: &str, text: &str) -> &Markdown {
        let entry = self
            .markdown
            .entry(key.to_owned())
            .or_insert_with(|| (text.to_owned(), Markdown::parse(text)));
        if entry.0 != text {
            *entry = (text.to_owned(), Markdown::parse(text));
        }
        &entry.1
    }

    /// The parse the pane draws a message of the thread shown from, as tests read it.
    pub fn markdown_of(&self, key: &str) -> Option<Markdown> {
        self.markdown.get(key).map(|(_, m)| m.clone())
    }

    // ---- what tests read

    /// The items of the thread shown, as text.
    pub fn items_shown(&self, cx: &gpui::App) -> Vec<ItemShown> {
        let live = self
            .shown_key(cx)
            .as_ref()
            .and_then(|key| self.info(key))
            .is_some_and(tv::live);
        self.drawn
            .iter()
            .map(|drawn| {
                let s = &drawn.shown;
                let open = self.is_open(&s.key);
                match &s.item {
                    Item::Posted(post) => ItemShown {
                        kind: "message",
                        text: post.text.clone(),
                        open: vec![],
                    },
                    Item::Input { text, .. } => ItemShown {
                        kind: "input",
                        text: tv::first_line(text),
                        open: if open { vec![text.clone()] } else { vec![] },
                    },
                    Item::Message { text, .. } => ItemShown {
                        kind: "message",
                        text: text.clone(),
                        open: vec![],
                    },
                    Item::Thinking { text, .. } => ItemShown {
                        kind: "thinking",
                        text: first_line(text),
                        open: if open { vec![text.clone()] } else { vec![] },
                    },
                    Item::Work(w) => ItemShown {
                        kind: "work",
                        text: w.summary(),
                        open: if open {
                            w.tools
                                .iter()
                                .flat_map(|t| {
                                    let mut rows = vec![call_line(t)];
                                    if self.is_open(&format!("{}:call:{}", s.key, t.call)) {
                                        rows.push(call_input(t));
                                        if let Some((out, _)) = call_output(t) {
                                            rows.push(out.to_owned());
                                        }
                                    }
                                    rows
                                })
                                .collect()
                        } else {
                            vec![]
                        },
                    },
                    Item::Delegated(t) => ItemShown {
                        kind: "delegated",
                        text: format!("Delegated {}", call_line(t)),
                        open: vec![],
                    },
                    Item::Subagent(sub) => ItemShown {
                        kind: "subagent",
                        text: format!(
                            "{} · {}",
                            tv::sub_title(sub),
                            tv::sub_state(sub, live).word()
                        ),
                        open: vec![],
                    },
                    Item::Action(a) => ItemShown {
                        kind: "action",
                        text: tv::action_line(a),
                        open: vec![],
                    },
                    Item::RunBoundary { title: text, .. } => ItemShown {
                        kind: "divider",
                        text: text.clone(),
                        open: vec![],
                    },
                    Item::Separator(at, what) => ItemShown {
                        kind: "separator",
                        text: what.words(at.turn),
                        open: vec![],
                    },
                    Item::Pack(_, chars) => ItemShown {
                        kind: "pack",
                        text: format!("Started from a start pack of {chars} characters"),
                        open: vec![],
                    },
                }
            })
            .collect()
    }

    /// The last line the thread said or thought, for the collapsed strip under the team.
    pub fn latest_thought(&self) -> Option<String> {
        let loaded = self.loaded.as_ref()?;
        loaded.view.blocks.iter().rev().find_map(|b| match b {
            x100_core::thread::Block::Text(_, t) | x100_core::thread::Block::Thinking(_, t) => t
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned),
            _ => None,
        })
    }

    /// The title of the thread shown: what its run was for, or what its subagent was asked.
    pub fn title_text(&self, cx: &gpui::App) -> Option<String> {
        let key = self.shown_key(cx)?;
        let info = self.info(&key)?;
        self.session.read(cx).project(self.project, |p, d| {
            x100_client::thread_view::header(p, d, info).title
        })
    }

    /// The key of each item, in order, for tests to toggle by.
    pub fn item_keys(&self) -> Vec<String> {
        self.drawn.iter().map(|r| r.shown.key.clone()).collect()
    }

    /// The path of threads shown, the run first.
    pub fn trail(&self, cx: &gpui::App) -> Vec<ThreadKey> {
        self.root(cx)
            .into_iter()
            .chain(self.path.iter().cloned())
            .collect()
    }

    /// The runs the selector offers: going ones, then earlier ones, with whether each is going.
    pub fn run_keys(&self, cx: &gpui::App) -> Vec<(ThreadKey, bool)> {
        let runs = self.runs(cx);
        runs.active
            .iter()
            .map(|t| (t.key.clone(), true))
            .chain(runs.earlier.iter().map(|t| (t.key.clone(), false)))
            .collect()
    }

    pub fn info_of(&self, key: &ThreadKey) -> Option<ThreadInfo> {
        self.info(key).cloned()
    }

    /// The foot's words and count, for the thread shown.
    pub fn foot(&self, cx: &gpui::App) -> Option<tv::Foot> {
        let loaded = self.loaded.as_ref()?;
        let info = self.info(&loaded.key)?;
        let _ = cx;
        Some(tv::foot(info, &loaded.view))
    }

    /// The raw terminal's view, while there is one: its pane, size and program's box.
    pub fn raw_terminal(&self) -> Option<Entity<TerminalView>> {
        self.raw.as_ref().map(|r| r.view.clone())
    }

    pub fn raw_shown(&self, cx: &gpui::App) -> Option<RawShown> {
        self.raw.as_ref().map(|r| r.shown(cx))
    }
}
