mod calls;
#[cfg(test)]
mod fixtures;
mod integrations;
mod manager;
mod platform;
mod stream;
mod transport;

pub mod capacity;
pub mod chrome;
pub mod daemon_settings;
pub mod file_links;
pub mod found_files;
pub mod link;
pub mod loglines;
pub mod models;
pub mod output_log;
pub mod overview;
pub mod paths;
pub mod references;
pub mod review;
pub mod roadmap;
pub mod spec_files;
pub mod stack;
pub mod table;
pub mod task_view;
pub mod team_view;
pub mod thread_controller;
pub mod thread_view;
pub mod threads;
pub mod throughput;
pub mod timeline;
pub mod tool_usage;
pub mod waiting;
pub mod wording;
pub mod words;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, oneshot};
use x100_core::file::FileRef;
use x100_core::fold::{Changes, DaemonPart, ProjectPart, ProjectState};
use x100_core::id::{FileId, MessageId, ProjectId};
use x100_core::run::Lease;
use x100_core::terminal::{Chunk, TermPos};
use x100_core::thread::{Pos, ThreadItem};
use x100_proto::{
    Bytes, Call, CreateProject, Method, Mismatch, ReadFile, RpcError, SendChat, Snapshot,
    UploadFile,
};

pub use stream::{Follow, TerminalStream, ThreadStream};
pub use transport::{Launch, Transport, wsl_relay};

#[derive(Debug, Clone)]
pub struct Options {
    pub transport: Transport,
    pub name: String,
    pub startup_timeout: Duration,
    pub on_demand: bool,
}

impl Options {
    pub fn with_transport(transport: Transport, name: impl Into<String>) -> Self {
        let startup_timeout = match transport {
            #[cfg(unix)]
            Transport::Socket { .. } => Duration::from_secs(10),
            Transport::Relay(_) => Duration::from_secs(30),
        };
        Self {
            transport,
            name: name.into(),
            startup_timeout,
            on_demand: false,
        }
    }

    pub fn on_demand(self) -> Self {
        Self {
            on_demand: true,
            ..self
        }
    }

    #[cfg(unix)]
    pub fn new(socket: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        let transport = Transport::Socket {
            path: socket.into(),
            launch: None,
        };
        Self::with_transport(transport, name)
    }

    pub fn from_flags(
        name: impl Into<String>,
        socket: Option<PathBuf>,
        daemon: Option<PathBuf>,
    ) -> Result<Options, String> {
        let transport = platform::transport(socket, daemon)?;
        Ok(Options::with_transport(transport, name))
    }

    pub fn local_dir(&self) -> Option<PathBuf> {
        match &self.transport {
            #[cfg(unix)]
            Transport::Socket { path, .. } => path.parent().map(PathBuf::from),
            Transport::Relay(_) => platform::data_dir(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("the connection to the daemon is down")]
    Disconnected,
    #[error("the client is closed")]
    Closed,
    #[error("no daemon answered: {0}")]
    NoDaemon(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error(transparent)]
    Mismatch(#[from] Mismatch),
    #[error("timed out")]
    Timeout,
}

impl ClientError {
    pub fn refused(&self) -> bool {
        use x100_proto::ErrorCode::{InvalidParams, NotFound, Rejected, WrongState};
        matches!(
            self,
            ClientError::Rpc(e) if matches!(e.code, InvalidParams | NotFound | Rejected | WrongState)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Awaiting {
    Connection,
    Handshake,
    Snapshot,
}

impl Awaiting {
    pub(crate) fn code(step: Option<Awaiting>) -> u8 {
        match step {
            None => 0,
            Some(Awaiting::Connection) => 1,
            Some(Awaiting::Handshake) => 2,
            Some(Awaiting::Snapshot) => 3,
        }
    }

    fn from_code(code: u8) -> Option<Awaiting> {
        match code {
            1 => Some(Awaiting::Connection),
            2 => Some(Awaiting::Handshake),
            3 => Some(Awaiting::Snapshot),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Reset,
    Connection {
        connected: bool,
    },
    Daemon(Changes<DaemonPart>),
    Project {
        project: ProjectId,
        changes: Changes<ProjectPart>,
    },
}

pub(crate) struct Shared {
    pub state: RwLock<Snapshot>,
    pub have_snapshot: std::sync::atomic::AtomicBool,
    pub awaiting: std::sync::atomic::AtomicU8,
    pub last_error: Mutex<Option<String>>,
    pub changes: broadcast::Sender<Change>,
    pub mismatch: Mutex<Option<Mismatch>>,
    pub connected: std::sync::atomic::AtomicBool,
}

pub(crate) enum Cmd {
    Request(
        Box<Call>,
        oneshot::Sender<Result<serde_json::Value, ClientError>>,
    ),
    Follow {
        target: Target,
        reply: oneshot::Sender<Result<u64, ClientError>>,
    },
    Unfollow(u64),
    Hold {
        held: Held,
        reply: oneshot::Sender<Result<(), ClientError>>,
    },
    Recheck(oneshot::Sender<()>),
    Reconnect,
    Close,
}

pub(crate) enum Held {
    Project(ProjectId),
    Everything,
}

pub(crate) enum Target {
    Terminal {
        project: ProjectId,
        lease: Lease,
        last: Option<TermPos>,
        items: mpsc::UnboundedSender<(TermPos, Chunk)>,
    },
    Thread {
        project: ProjectId,
        thread: x100_core::thread::ThreadAddress,
        last: Option<Pos>,
        open_lead_rows: Option<std::collections::BTreeSet<Pos>>,
        items: mpsc::UnboundedSender<(Option<Pos>, ThreadItem)>,
    },
}

struct Inner {
    shared: Arc<Shared>,
    cmds: mpsc::UnboundedSender<Cmd>,
    answers_within: Duration,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Close);
    }
}

#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl Client {
    pub async fn connect(options: Options) -> Result<Client, ClientError> {
        let limit = options.startup_timeout;
        let (client, ready) = Client::start(options);
        match tokio::time::timeout(limit, ready).await {
            Ok(ready) => ready.map_err(|_| ClientError::Closed)??,
            Err(_) => {
                return Err(ClientError::NoDaemon(client.last_error().unwrap_or_else(
                    || format!("nothing answered in {} s", limit.as_secs()),
                )));
            }
        }
        Ok(client)
    }

    pub fn start(options: Options) -> (Client, oneshot::Receiver<Result<(), ClientError>>) {
        let answers_within = options.startup_timeout;
        let (changes, _) = broadcast::channel(4096);
        let shared = Arc::new(Shared {
            state: RwLock::new(Snapshot::default()),
            have_snapshot: false.into(),
            awaiting: Awaiting::code(Some(Awaiting::Connection)).into(),
            last_error: Mutex::new(None),
            changes,
            mismatch: Mutex::new(None),
            connected: false.into(),
        });
        let (cmds, rx) = mpsc::unbounded_channel();
        let (ready_tx, ready) = oneshot::channel();
        tokio::spawn(manager::run(options, Arc::clone(&shared), rx, ready_tx));
        let client = Client {
            inner: Arc::new(Inner {
                shared,
                cmds,
                answers_within,
            }),
        };
        (client, ready)
    }

    pub async fn request<M: Method + Into<Call>>(
        &self,
        params: M,
    ) -> Result<M::Result, ClientError> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .cmds
            .send(Cmd::Request(Box::new(params.into()), tx))
            .map_err(|_| ClientError::Closed)?;
        let value = rx.await.map_err(|_| ClientError::Closed)??;
        serde_json::from_value(value)
            .map_err(|e| ClientError::Protocol(format!("a malformed result of {}: {e}", M::NAME)))
    }

    pub fn is_ready(&self) -> bool {
        self.inner
            .shared
            .have_snapshot
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn awaiting(&self) -> Option<Awaiting> {
        Awaiting::from_code(
            self.inner
                .shared
                .awaiting
                .load(std::sync::atomic::Ordering::SeqCst),
        )
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner
            .shared
            .last_error
            .lock()
            .expect("last error lock")
            .clone()
    }

    pub fn mismatch(&self) -> Option<Mismatch> {
        self.inner
            .shared
            .mismatch
            .lock()
            .expect("mismatch lock")
            .clone()
    }

    pub fn stale(&self) -> Option<link::Stale> {
        use std::sync::atomic::Ordering;
        let shared = &self.inner.shared;
        if !shared.have_snapshot.load(Ordering::SeqCst) || shared.connected.load(Ordering::SeqCst) {
            return None;
        }
        Some(match self.mismatch() {
            Some(m) => link::Stale::OtherBuild(m),
            None => link::Stale::Lost,
        })
    }

    pub async fn recheck(&self) -> Option<link::Stale> {
        let (done, settled) = oneshot::channel();
        if self.inner.cmds.send(Cmd::Recheck(done)).is_ok() {
            let _ = settled.await;
        }
        self.stale()
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&Snapshot) -> R) -> R {
        f(&self.inner.shared.state.read().expect("state lock"))
    }

    pub fn state(&self) -> Snapshot {
        self.with_state(Snapshot::clone)
    }

    pub fn project(&self, id: ProjectId) -> Option<ProjectState> {
        self.with_state(|s| s.projects.get(&id).cloned())
    }

    pub async fn hold(&self, project: ProjectId) -> Result<(), ClientError> {
        self.held(Held::Project(project)).await
    }

    pub async fn hold_everything(&self) -> Result<(), ClientError> {
        self.held(Held::Everything).await
    }

    async fn held(&self, held: Held) -> Result<(), ClientError> {
        let (reply, answer) = oneshot::channel();
        self.inner
            .cmds
            .send(Cmd::Hold { held, reply })
            .map_err(|_| ClientError::Closed)?;
        tokio::time::timeout(self.inner.answers_within, answer)
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(|_| ClientError::Closed)?
    }

    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.inner.shared.changes.subscribe()
    }

    pub async fn wait_for<T>(
        &self,
        timeout: Duration,
        mut f: impl FnMut(&Snapshot) -> Option<T>,
    ) -> Result<T, ClientError> {
        let mut changes = self.changes();
        let wait = async {
            loop {
                if let Some(found) = self.with_state(&mut f) {
                    return found;
                }
                match changes.recv().await {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
                }
            }
        };
        tokio::time::timeout(timeout, wait)
            .await
            .map_err(|_| ClientError::Timeout)
    }

    pub async fn follow_thread(
        &self,
        project: ProjectId,
        thread: impl Into<x100_core::thread::ThreadAddress>,
        after: Option<Pos>,
    ) -> Result<ThreadStream, ClientError> {
        let (items, rx) = mpsc::unbounded_channel();
        let thread = thread.into();
        let target = Target::Thread {
            project,
            open_lead_rows: (thread == x100_core::thread::ThreadAddress::lead())
                .then(Default::default),
            thread,
            last: after,
            items,
        };
        let id = self.follow(target).await?;
        Ok(Follow::new(id, rx, self.inner.cmds.clone()))
    }

    pub async fn follow_terminal(
        &self,
        project: ProjectId,
        lease: Lease,
        after: Option<TermPos>,
    ) -> Result<TerminalStream, ClientError> {
        let (items, rx) = mpsc::unbounded_channel();
        let target = Target::Terminal {
            project,
            lease,
            last: after,
            items,
        };
        let id = self.follow(target).await?;
        Ok(Follow::new(id, rx, self.inner.cmds.clone()))
    }

    async fn follow(&self, target: Target) -> Result<u64, ClientError> {
        let (reply, answer) = oneshot::channel();
        self.inner
            .cmds
            .send(Cmd::Follow { target, reply })
            .map_err(|_| ClientError::Closed)?;
        answer.await.map_err(|_| ClientError::Closed)?
    }

    pub async fn create_project(
        &self,
        source: x100_proto::ProjectSource,
    ) -> Result<ProjectId, ClientError> {
        let created = self
            .request(CreateProject {
                source,
                settings: None,
            })
            .await?;
        Ok(created.project)
    }

    pub async fn steer(
        &self,
        project: ProjectId,
        agent: x100_core::id::AgentId,
        body: String,
        attachments: Vec<FileId>,
    ) -> Result<(), ClientError> {
        self.steer_with(project, agent, body, attachments, None)
            .await
    }

    pub async fn steer_with(
        &self,
        project: ProjectId,
        agent: x100_core::id::AgentId,
        body: String,
        attachments: Vec<FileId>,
        pick: Option<x100_core::message::ChatPick>,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::SteerAgent {
            project,
            agent,
            body,
            attachments,
            pick,
        })
        .await?;
        Ok(())
    }

    pub async fn send_chat(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
    ) -> Result<MessageId, ClientError> {
        self.send_chat_with(project, body, attachments, in_reply_to, None)
            .await
    }

    pub async fn send_chat_with(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
    ) -> Result<MessageId, ClientError> {
        self.send_chat_in(project, body, attachments, in_reply_to, pick, None)
            .await
    }

    pub async fn send_chat_in(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
        target: impl Into<Option<x100_core::message::ChatTarget>>,
    ) -> Result<MessageId, ClientError> {
        let sent = self
            .request(SendChat {
                target: target.into(),
                project,
                body: body.into(),
                attachments,
                in_reply_to,
                pick,
            })
            .await?;
        Ok(sent.message)
    }

    pub async fn upload_file(
        &self,
        project: ProjectId,
        name: impl Into<String>,
        media_type: impl Into<String>,
        data: Vec<u8>,
    ) -> Result<FileRef, ClientError> {
        let uploaded = self
            .request(UploadFile {
                project,
                name: name.into(),
                media_type: media_type.into(),
                data: Bytes(data),
            })
            .await?;
        Ok(uploaded.file)
    }

    pub async fn read_file(
        &self,
        project: ProjectId,
        file: FileId,
    ) -> Result<(FileRef, Vec<u8>), ClientError> {
        let content = self.request(ReadFile { project, file }).await?;
        Ok((content.file, content.data.0))
    }

    pub fn reconnect(&self) {
        let _ = self.inner.cmds.send(Cmd::Reconnect);
    }
}

pub mod project_picker;
pub mod questions;

pub fn runtime(workers: usize) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
}
