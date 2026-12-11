use tokio::sync::mpsc::UnboundedSender;
use tokio_util::task::AbortOnDropHandle;
use x100_client::chrome::Chrome;
use x100_client::thread_controller::{self as tc, Adapter, Delivery, ThreadController};
use x100_client::thread_view as tv;
use x100_client::{Client, ClientError};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_core::run::Lease;
use x100_core::terminal::{Chunk, ChunkKind};
use x100_core::thread::{ThreadAddress, ThreadInfo, ThreadItem, ThreadKey, View};
use x100_proto::{ErrorCode, ListThreads};

use crate::msg::Msg;

const DEFAULT_SIZE: (u16, u16) = (40, 100);

pub struct Screen {
    pub lease: Lease,
    pub parser: vt100::Parser,
    chrome: Option<Chrome>,
    pub state: ScreenState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenState {
    Opening,
    Following,
    Refused(String),
}

impl Screen {
    pub fn rows(&self) -> Vec<String> {
        let mut rows = self.screen_rows();
        rows.truncate(rows.len() - self.chrome_rows());
        rows
    }

    fn screen_rows(&self) -> Vec<String> {
        let screen = self.parser.screen();
        screen.rows(0, screen.size().1).collect()
    }

    fn chrome_rows(&self) -> usize {
        self.chrome.map_or(0, |c| c.rows(&self.screen_rows()))
    }

    fn rows_for(&self, rows: u16) -> u16 {
        rows.saturating_add(u16::try_from(self.chrome_rows()).unwrap_or(u16::MAX))
    }
}

struct Link {
    client: Client,
    tx: UnboundedSender<Msg>,
    handle: tokio::runtime::Handle,
    project: ProjectId,
    token: u64,
}

impl Adapter for Link {
    type Handle = AbortOnDropHandle<()>;

    fn list(&mut self, agent: AgentId) {
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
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

    fn follow(&mut self, key: ThreadKey) -> AbortOnDropHandle<()> {
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        AbortOnDropHandle::new(self.handle.spawn(async move {
            let address = ThreadAddress::Run(key.clone());
            tc::follow(&client, project, address, tokio::time::sleep, |delivery| {
                let notice = match delivery {
                    Delivery::Rows(rows) => {
                        return rows.into_iter().all(|row| {
                            let key = key.clone();
                            let row = Box::new(row);
                            tx.send(Msg::ThreadRow { token, key, row }).is_ok()
                        });
                    }
                    Delivery::Open => None,
                    Delivery::Lost(why) => Some(why),
                };
                let key = key.clone();
                tx.send(Msg::ThreadFollow { token, key, notice }).is_ok()
            })
            .await;
        }))
    }

    fn follow_lead(&mut self) -> AbortOnDropHandle<()> {
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        AbortOnDropHandle::new(self.handle.spawn(async move {
            let lead = ThreadAddress::lead();
            tc::follow(&client, project, lead, tokio::time::sleep, |delivery| {
                let Delivery::Rows(rows) = delivery else {
                    return true;
                };
                rows.into_iter().all(|row| {
                    let row = Box::new(row);
                    tx.send(Msg::LeadRow { token, row }).is_ok()
                })
            })
            .await;
        }))
    }

    fn read_older(&mut self, key: ThreadKey) -> AbortOnDropHandle<()> {
        let (client, tx, project, token) = (
            self.client.clone(),
            self.tx.clone(),
            self.project,
            self.token,
        );
        AbortOnDropHandle::new(self.handle.spawn(async move {
            let result = tv::read_run(&client, project, &key).await;
            let _ = tx.send(Msg::OlderRun { token, key, result });
        }))
    }
}

pub type Controller = ThreadController<AbortOnDropHandle<()>>;

pub struct Linked {
    pub client: Client,
    pub project: ProjectId,
    pub token: u64,
    pub tx: UnboundedSender<Msg>,
    pub handle: tokio::runtime::Handle,
}

pub struct ThreadUi {
    controller: Controller,
    link: Link,
    pub raw_on: bool,
    pub screen: Option<Screen>,
    screen_follow: Option<AbortOnDropHandle<()>>,
    sized: Option<(Lease, (u16, u16))>,
}

impl std::ops::Deref for ThreadUi {
    type Target = Controller;

    fn deref(&self) -> &Controller {
        &self.controller
    }
}

impl ThreadUi {
    pub fn open(link: Linked, agent: AgentId) -> ThreadUi {
        ThreadUi::with(link, ThreadController::new(agent))
    }

    pub fn run(link: Linked, key: ThreadKey) -> ThreadUi {
        ThreadUi::with(link, ThreadController::for_run(key))
    }

    fn with(link: Linked, controller: Controller) -> ThreadUi {
        let Linked {
            client,
            project,
            token,
            tx,
            handle,
        } = link;
        let mut ui = ThreadUi {
            controller,
            link: Link {
                client,
                tx,
                handle,
                project,
                token,
            },
            raw_on: false,
            screen: None,
            screen_follow: None,
            sized: None,
        };
        ui.relist();
        ui
    }

    pub fn token(&self) -> u64 {
        self.link.token
    }

    pub fn relist(&mut self) {
        self.controller.relist(&mut self.link);
    }

    pub fn threads_arrived(
        &mut self,
        result: Result<Vec<ThreadInfo>, ClientError>,
        p: &ProjectState,
        d: &DaemonState,
    ) {
        if self.controller.listed(result.ok(), &mut self.link) {
            self.sync(p, d);
        }
    }

    pub fn lead_row(&mut self, row: ThreadItem) {
        self.controller.lead_rows([row]);
    }

    pub fn follow_lead(&mut self) {
        self.controller.follow_lead(&mut self.link);
    }

    pub fn sync(&mut self, p: &ProjectState, d: &DaemonState) {
        let runs = self.controller.runs(p);
        self.controller.sync(&runs, &mut self.link);
        if self.raw_on {
            self.ensure_screen(p, d);
        }
    }

    pub fn following(&mut self, key: &ThreadKey, notice: Option<String>) {
        self.controller.following(key, notice);
    }

    pub fn row(&mut self, key: &ThreadKey, row: ThreadItem) {
        self.controller.rows(key, [row], &mut self.link);
    }

    pub fn pick_run(&mut self, key: ThreadKey, p: &ProjectState, d: &DaemonState) {
        self.controller.select_run(key);
        self.sync(p, d);
        self.read_older(p);
    }

    pub fn follow_newest(&mut self, p: &ProjectState, d: &DaemonState) {
        if self.controller.follow_newest() {
            self.sync(p, d);
        }
    }

    pub fn read_older(&mut self, p: &ProjectState) {
        if self.raw_on {
            return;
        }
        let runs = self.controller.runs(p);
        self.controller.read_older(&runs, &mut self.link);
    }

    pub fn older_arrived(&mut self, key: ThreadKey, result: Result<View, ClientError>) {
        self.controller
            .older_arrived(key, result.map_err(|e| e.to_string()));
    }

    pub fn child_key(&self, row: &str, call: &str, p: &ProjectState) -> Option<ThreadKey> {
        self.controller
            .child_key(row, call, &self.controller.runs(p))
    }

    pub fn toggle(&mut self, key: &str) {
        self.controller.toggle(key);
    }

    pub fn toggle_raw(&mut self, p: &ProjectState, d: &DaemonState) {
        self.raw_on = !self.raw_on;
        if self.raw_on {
            self.ensure_screen(p, d);
        }
    }

    fn ensure_screen(&mut self, p: &ProjectState, d: &DaemonState) {
        let Some(root) = self.controller.root(&self.controller.runs(p)) else {
            self.screen = None;
            return;
        };
        let Some(lease) = p.run(root.run).and_then(|r| r.latest()) else {
            self.screen = None;
            return;
        };
        if self.screen.as_ref().is_some_and(|s| s.lease == lease) {
            return;
        }
        self.screen_follow = None;
        self.screen = None;
        let Some(info) = self.controller.info(&root) else {
            return;
        };
        if !info.terminal {
            return;
        }
        let chrome = info
            .harness
            .and_then(|h| d.harness(h))
            .and_then(|h| Chrome::of(&h.kind));
        let (rows, cols) = DEFAULT_SIZE;
        self.screen = Some(Screen {
            lease,
            parser: vt100::Parser::new(rows, cols, 0),
            chrome,
            state: ScreenState::Opening,
        });
        let (client, tx, project, token) = (
            self.link.client.clone(),
            self.link.tx.clone(),
            self.link.project,
            self.link.token,
        );
        let follow = self.link.handle.spawn(async move {
            let mut stream = match client.follow_terminal(project, lease, None).await {
                Ok(s) => s,
                Err(e) => {
                    let no_terminal =
                        matches!(&e, ClientError::Rpc(r) if r.code == ErrorCode::NotFound);
                    let _ = tx.send(Msg::TerminalRefused {
                        token,
                        lease,
                        no_terminal,
                        error: e.to_string(),
                    });
                    return;
                }
            };
            let _ = tx.send(Msg::TerminalOpened { token, lease });
            while let Some((_, chunk)) = stream.next().await {
                if tx
                    .send(Msg::Chunk {
                        token,
                        lease,
                        chunk,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        self.screen_follow = Some(AbortOnDropHandle::new(follow));
    }

    pub fn terminal_opened(&mut self, lease: Lease) {
        if let Some(s) = self.screen.as_mut().filter(|s| s.lease == lease) {
            s.state = ScreenState::Following;
        }
    }

    pub fn chunk(&mut self, lease: Lease, chunk: Chunk) {
        let Some(s) = self.screen.as_mut().filter(|s| s.lease == lease) else {
            return;
        };
        match chunk.what {
            ChunkKind::Resize { cols, rows } => s.parser.set_size(rows, cols),
            ChunkKind::Output { bytes } => s.parser.process(&bytes.0),
        }
    }

    pub fn terminal_refused(&mut self, lease: Lease, no_terminal: bool, error: &str) {
        let line = if no_terminal {
            "This run has no terminal to show.".to_owned()
        } else {
            format!("The terminal could not be followed ({error}).")
        };
        if let Some(s) = self.screen.as_mut().filter(|s| s.lease == lease) {
            s.state = ScreenState::Refused(line);
        }
    }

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
            .filter(|s| p.lease(s.lease).is_some_and(|d| d.state.is_live()))
        else {
            return;
        };
        let (lease, cols, rows) = (
            s.lease,
            cols.clamp(min.0, max.0),
            s.rows_for(rows).clamp(min.1, max.1),
        );
        if self.sized == Some((lease, (cols, rows))) {
            return;
        }
        self.sized = Some((lease, (cols, rows)));
        let (client, project) = (self.link.client.clone(), self.link.project);
        self.link.handle.spawn(async move {
            let _ = client.resize_terminal(project, lease.run, cols, rows).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::id::RunId;

    #[test]
    fn a_recorded_terminal_becomes_the_screen_rows() {
        let raw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../x100-app/tests/data/claude.raw"
        ))
        .expect("the recording");
        let mut screen = Screen {
            lease: Lease::first(RunId::from_u128(1)),
            parser: vt100::Parser::new(40, 120, 0),
            chrome: Some(Chrome::ClaudeCode),
            state: ScreenState::Following,
        };
        screen.parser.process(&raw);
        let rows = screen.rows();
        assert_eq!(rows.len(), 40);
        assert!(rows.iter().any(|r| r.contains("Resume this session with:")));
        assert!(rows.iter().any(|r| r.contains("claude --resume ")));
    }

    fn recorded(program: &str, chrome: Option<Chrome>) -> Screen {
        let path = format!(
            "{}/../x100-client/tests/data/screens/{program}-ended-70x20.jsonl",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut screen = Screen {
            lease: Lease::first(RunId::from_u128(1)),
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

            let unknown = recorded(program, None);
            assert_eq!(unknown.rows(), whole, "{program}");
            assert_eq!(unknown.rows_for(30), 30, "{program}");
        }
    }
}
