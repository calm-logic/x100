//! What every interface shares: the connection to the daemon, and the state each tab draws from.
//!
//! A [`Client`] connects to the daemon over its [`Transport`] (starting the daemon if nothing
//! answers and it was told how), says hello, takes a snapshot of every log, and then applies each
//! event to that snapshot with core's own `apply`, so it holds exactly what the daemon's folds hold. It keeps
//! the connection: when it drops, the client connects again and resumes from the sequence number
//! of each log it had reached, so no event is lost or repeated. What changed is announced on a
//! [`Change`] stream, in core's [`Changes`] terms, so an interface redraws only that.
//!
//! The client holds no logic beyond that. Requests are the protocol's own typed params. The wording
//! modules are here, not in an interface, so the desktop app and the terminal say the same words.

mod calls;
mod integrations;
mod manager;
mod platform;
mod stream;
mod transport;

/// Which rows of a terminal driver's screen are its program's own input box and hints.
pub mod capacity;
pub mod chrome;
/// The daemon's own settings, those for every project, as both interfaces show and change them.
pub mod daemon_settings;
pub mod history;
/// An agent's transcript as log text, and the words for its drivers.
pub mod loglines;
/// The objective's rounds, its curve and its form, as both interfaces show them.
pub mod objective;
pub mod output_log;
pub mod paths;
/// The Tasks tab as a living roadmap, and the thread a task or a file opens to.
pub mod review;
pub mod roadmap;
/// What waits for the builder across every project, and which of it is new.
pub mod waiting;
/// How each event reads in the Log.
pub mod wording;
/// Plain words for the state's values, shared so both interfaces say the same thing.
pub mod words;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio::sync::{broadcast, mpsc, oneshot};
use x100_core::file::FileRef;
use x100_core::fold::{Changes, DaemonPart, ProjectPart, ProjectState};
use x100_core::id::{AgentId, DriverId, FileId, MessageId, ProjectId};
use x100_core::terminal::{Chunk, TermPos};
use x100_core::transcript::{Entry, Pos};
use x100_proto::{
    Bytes, Call, CreateProject, Method, Mismatch, ReadFile, RpcError, SendChat, Snapshot,
    UploadFile,
};

pub use stream::{Follow, TerminalStream, TranscriptStream};
pub use transport::{Launch, Transport, wsl_relay};

#[derive(Debug, Clone)]
pub struct Options {
    pub transport: Transport,
    /// Who is connecting, for the daemon's log.
    pub name: String,
    /// How long [`Client::connect`] tries before it gives up.
    pub startup_timeout: Duration,
}

impl Options {
    pub fn with_transport(transport: Transport, name: impl Into<String>) -> Self {
        let startup_timeout = match transport {
            #[cfg(unix)]
            Transport::Socket { .. } => Duration::from_secs(10),
            // `wsl.exe` may first have to start WSL's virtual machine, which takes seconds.
            Transport::Relay(_) => Duration::from_secs(30),
        };
        Self {
            transport,
            name: name.into(),
            startup_timeout,
        }
    }

    /// The daemon's socket, with nothing to start if nothing answers there.
    #[cfg(unix)]
    pub fn new(socket: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        let transport = Transport::Socket {
            path: socket.into(),
            launch: None,
        };
        Self::with_transport(transport, name)
    }

    /// Options for an interface started with an optional `--socket` and `--daemon`, each a path
    /// on the daemon's machine: the socket on Linux and macOS, the relay into WSL on Windows.
    pub fn from_flags(
        name: impl Into<String>,
        socket: Option<PathBuf>,
        daemon: Option<PathBuf>,
    ) -> Result<Options, String> {
        let transport = platform::transport(socket, daemon)?;
        Ok(Options::with_transport(transport, name))
    }

    /// A folder on this machine for an interface's own files, such as the terminal's last tab:
    /// beside the socket when there is one.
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
    /// The daemon refused the request.
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// The connection was lost before the answer came, or is not up. The request may or may not
    /// have been carried out.
    #[error("the connection to the daemon is down")]
    Disconnected,
    /// The client was closed.
    #[error("the client is closed")]
    Closed,
    #[error("no daemon answered: {0}")]
    NoDaemon(String),
    /// The daemon said something this client does not understand.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The daemon is another build, and the connection ended.
    #[error(transparent)]
    Mismatch(#[from] Mismatch),
    #[error("timed out")]
    Timeout,
}

/// What changed in the held state. After `Reset` everything may have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The state was replaced by a new snapshot.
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
    /// Whether `state` has ever been filled by a snapshot, so a reconnect knows to resume.
    pub have_snapshot: std::sync::atomic::AtomicBool,
    pub changes: broadcast::Sender<Change>,
    /// Why the last attempt to reconnect was refused, while the daemon is another build.
    pub mismatch: Mutex<Option<Mismatch>>,
}

pub(crate) enum Cmd {
    Request(
        Call,
        oneshot::Sender<Result<serde_json::Value, ClientError>>,
    ),
    Follow {
        target: Target,
        reply: oneshot::Sender<Result<u64, ClientError>>,
    },
    Unfollow(u64),
    Reconnect,
    Close,
}

/// What a [`Follow`] follows, how far it has been handed on, and where its items go.
pub(crate) enum Target {
    Transcript {
        project: ProjectId,
        agent: AgentId,
        last: Option<Pos>,
        items: mpsc::UnboundedSender<(Pos, Entry)>,
    },
    Terminal {
        project: ProjectId,
        driver: DriverId,
        last: Option<TermPos>,
        items: mpsc::UnboundedSender<(TermPos, Chunk)>,
    },
}

struct Inner {
    shared: Arc<Shared>,
    cmds: mpsc::UnboundedSender<Cmd>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Close);
    }
}

/// A connection to the daemon and the state folded from its logs. Cloning shares both; the
/// connection closes with the last clone.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl Client {
    /// Connects, and returns once the first snapshot is held.
    pub async fn connect(options: Options) -> Result<Client, ClientError> {
        let (client, ready) = Client::start(options);
        ready.await.map_err(|_| ClientError::Closed)??;
        Ok(client)
    }

    /// Starts connecting and returns at once, for an interface that shows itself before the
    /// daemon answers. The state is empty until `ready` says the first snapshot is held, which is
    /// announced as [`Change::Reset`]. If `ready` gives an error, the client has stopped trying.
    /// Must be called within a Tokio runtime.
    pub fn start(options: Options) -> (Client, oneshot::Receiver<Result<(), ClientError>>) {
        let (changes, _) = broadcast::channel(4096);
        let shared = Arc::new(Shared {
            state: RwLock::new(Snapshot::default()),
            have_snapshot: false.into(),
            changes,
            mismatch: Mutex::new(None),
        });
        let (cmds, rx) = mpsc::unbounded_channel();
        let (ready_tx, ready) = oneshot::channel();
        tokio::spawn(manager::run(options, Arc::clone(&shared), rx, ready_tx));
        let client = Client {
            inner: Arc::new(Inner { shared, cmds }),
        };
        (client, ready)
    }

    /// Sends a request and waits for its typed result.
    pub async fn request<M: Method + Into<Call>>(
        &self,
        params: M,
    ) -> Result<M::Result, ClientError> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .cmds
            .send(Cmd::Request(params.into(), tx))
            .map_err(|_| ClientError::Closed)?;
        let value = rx.await.map_err(|_| ClientError::Closed)??;
        serde_json::from_value(value)
            .map_err(|e| ClientError::Protocol(format!("a malformed result of {}: {e}", M::NAME)))
    }

    /// While the connection is down because the daemon is now another build, why. A view that
    /// says the connection is down says this instead.
    pub fn mismatch(&self) -> Option<Mismatch> {
        self.inner
            .shared
            .mismatch
            .lock()
            .expect("mismatch lock")
            .clone()
    }

    /// Reads the held state: the daemon's and every project's.
    pub fn with_state<R>(&self, f: impl FnOnce(&Snapshot) -> R) -> R {
        f(&self.inner.shared.state.read().expect("state lock"))
    }

    pub fn state(&self) -> Snapshot {
        self.with_state(Snapshot::clone)
    }

    pub fn project(&self, id: ProjectId) -> Option<ProjectState> {
        self.with_state(|s| s.projects.get(&id).cloned())
    }

    /// What changes from now on. A receiver that falls too far behind gets `Lagged` and should
    /// redraw everything.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.inner.shared.changes.subscribe()
    }

    /// Waits until `f` returns something for the held state, checking after every change.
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

    /// Follows an agent's transcript from after `after`, across reconnects, each entry once.
    pub async fn follow_transcript(
        &self,
        project: ProjectId,
        agent: AgentId,
        after: Option<Pos>,
    ) -> Result<TranscriptStream, ClientError> {
        let (items, rx) = mpsc::unbounded_channel();
        let target = Target::Transcript {
            project,
            agent,
            last: after,
            items,
        };
        let id = self.follow(target).await?;
        Ok(Follow::new(id, rx, self.inner.cmds.clone()))
    }

    /// Follows a terminal driver's terminal from after `after`, across reconnects, each chunk
    /// once. A driver without a terminal is `not_found`.
    pub async fn follow_terminal(
        &self,
        project: ProjectId,
        driver: DriverId,
        after: Option<TermPos>,
    ) -> Result<TerminalStream, ClientError> {
        let (items, rx) = mpsc::unbounded_channel();
        let target = Target::Terminal {
            project,
            driver,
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

    /// Creates a project with the daemon's default settings, as the builder sends its first
    /// message. It has no name or code until its CEO sets it up, unless `dir` names an existing
    /// folder to start on.
    pub async fn create_project(&self, dir: Option<String>) -> Result<ProjectId, ClientError> {
        let created = self
            .request(CreateProject {
                dir,
                settings: None,
            })
            .await?;
        Ok(created.project)
    }

    /// Sends a message to the CEO, answering `in_reply_to` if it is one of its questions.
    pub async fn send_chat(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
    ) -> Result<MessageId, ClientError> {
        self.send_chat_with(project, body, attachments, in_reply_to, None, None)
            .await
    }

    pub async fn send_chat_with(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        model: Option<x100_core::harness::ModelName>,
        effort: Option<x100_core::effort::Effort>,
    ) -> Result<MessageId, ClientError> {
        let sent = self
            .request(SendChat {
                project,
                body: body.into(),
                attachments,
                in_reply_to,
                model,
                effort,
            })
            .await?;
        Ok(sent.message)
    }

    /// Uploads a file's bytes to the project, to attach to a message.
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

    /// Reads a file's bytes.
    pub async fn read_file(
        &self,
        project: ProjectId,
        file: FileId,
    ) -> Result<(FileRef, Vec<u8>), ClientError> {
        let content = self.request(ReadFile { project, file }).await?;
        Ok((content.file, content.data.0))
    }

    /// Drops the connection. The client connects again by itself and resumes where it was.
    pub fn reconnect(&self) {
        let _ = self.inner.cmds.send(Cmd::Reconnect);
    }
}
