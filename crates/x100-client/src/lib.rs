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
pub mod link;
/// An agent's transcript as log text, and the words for its drivers.
pub mod loglines;
/// An agent's memory in its two tiers, long-term notes and the scratchpad, as separate sections.
pub mod memory;
/// The objective's rounds, its curve and its form, as both interfaces show them.
pub mod objective;
/// The words for an agent's drivers: what each was, why it started and why it ended.
pub mod output_log;
pub mod paths;
/// The Tasks tab as a living roadmap, and the thread a task or a file opens to.
pub mod review;
pub mod roadmap;
pub mod task_view;
pub mod team_view;
/// A thread as a builder reads it: the items, summary rows and cards both interfaces draw.
pub mod thread_view;
/// Threads as text: the list of them, and the rows of one.
pub mod threads;
/// Task throughput over time, as the CLI and the builder's MCP server word it.
pub mod throughput;
pub mod timeline;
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
use x100_core::thread::{Cursor as ThreadCursor, Row, ThreadKey};
use x100_core::transcript::{Entry, Pos};
use x100_proto::{
    Bytes, Call, CreateProject, Method, Mismatch, ReadFile, RpcError, SendChat, Snapshot,
    UploadFile,
};

pub use stream::{Follow, TerminalStream, ThreadStream, TranscriptStream};
pub use transport::{Launch, Transport, wsl_relay};

#[derive(Debug, Clone)]
pub struct Options {
    pub transport: Transport,
    /// Who is connecting, for the daemon's log.
    pub name: String,
    /// How long [`Client::connect`] tries before it gives up, and how long one first handshake
    /// may take before that attempt is dropped and tried again. [`Client::start`] itself never
    /// gives up for want of an answer.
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

/// What a client that does not hold the daemon's state yet is waiting for, from the first try to
/// the first snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Awaiting {
    /// Nothing has answered on the transport yet: no socket, or no relay that stays up.
    Connection,
    /// A connection is open and the daemon has not said welcome.
    Handshake,
    /// The daemon said welcome and its snapshot of every log is on its way.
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
    /// Before the first snapshot, the step the client waits on, as [`Awaiting::code`].
    pub awaiting: std::sync::atomic::AtomicU8,
    /// Why the last try before the first snapshot did not get there, for an interface to say.
    pub last_error: Mutex<Option<String>>,
    pub changes: broadcast::Sender<Change>,
    /// Why the last attempt to reconnect was refused, while the daemon is another build.
    pub mismatch: Mutex<Option<Mismatch>>,
    /// Whether a session is up and following the daemon's logs, as the last
    /// [`Change::Connection`] said.
    pub connected: std::sync::atomic::AtomicBool,
}

pub(crate) enum Cmd {
    /// Boxed, as a call is far larger than any other command.
    Request(
        Box<Call>,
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
    Thread {
        project: ProjectId,
        thread: ThreadKey,
        last: ThreadCursor,
        items: mpsc::UnboundedSender<(ThreadCursor, Row)>,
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
    /// Connects, and returns once the first snapshot is held. Gives up after the options'
    /// `startup_timeout` with [`ClientError::NoDaemon`], saying why the last try failed.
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

    /// Starts connecting and returns at once, for an interface that shows itself before the
    /// daemon answers. The state is empty until the first snapshot is held: then `ready` gives
    /// `Ok`, [`Client::is_ready`] is true and [`Change::Reset`] is announced. A try that fails
    /// before then, a relay that stops or a daemon that goes away, is tried again with the
    /// usual backoff, for as long as the client lives. `ready` gives an error only when trying
    /// again cannot help: the daemon is another build, the daemon could not be launched, or the
    /// client was closed. Then the client has stopped trying. An interface that subscribes to
    /// [`Client::changes`] after the first snapshot reads [`Client::is_ready`] to know it was
    /// missed. Must be called within a Tokio runtime.
    pub fn start(options: Options) -> (Client, oneshot::Receiver<Result<(), ClientError>>) {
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
            .send(Cmd::Request(Box::new(params.into()), tx))
            .map_err(|_| ClientError::Closed)?;
        let value = rx.await.map_err(|_| ClientError::Closed)??;
        serde_json::from_value(value)
            .map_err(|e| ClientError::Protocol(format!("a malformed result of {}: {e}", M::NAME)))
    }

    /// Whether the client holds a snapshot of the daemon's state. Read after subscribing to
    /// [`Client::changes`], it says whether the first [`Change::Reset`] came before that.
    pub fn is_ready(&self) -> bool {
        self.inner
            .shared
            .have_snapshot
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Before the first snapshot, the step the client is waiting on; `None` once it was held.
    pub fn awaiting(&self) -> Option<Awaiting> {
        Awaiting::from_code(
            self.inner
                .shared
                .awaiting
                .load(std::sync::atomic::Ordering::SeqCst),
        )
    }

    /// Why the last try before the first snapshot failed, while the client is still trying.
    pub fn last_error(&self) -> Option<String> {
        self.inner
            .shared
            .last_error
            .lock()
            .expect("last error lock")
            .clone()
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

    /// Why the state held is not the daemon's now, once a snapshot was held: the connection is
    /// down, or the daemon is now another build. `None` while it is followed, and before the
    /// first snapshot, which [`Client::awaiting`] says. Every client reads this one answer, so
    /// none answers from a snapshot the daemon has moved on from.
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

    /// Follows a thread from after `after`, across reconnects, each row once. The rows of the
    /// agent's transcript and of the project's log come in the order a read gives them, and each
    /// comes with the cursor to resume from after it.
    pub async fn follow_thread(
        &self,
        project: ProjectId,
        thread: ThreadKey,
        after: ThreadCursor,
    ) -> Result<ThreadStream, ClientError> {
        let (items, rx) = mpsc::unbounded_channel();
        let target = Target::Thread {
            project,
            thread,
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

    pub async fn steer(
        &self,
        project: ProjectId,
        agent: x100_core::id::AgentId,
        body: String,
        attachments: Vec<FileId>,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::SteerAgent {
            project,
            agent,
            body,
            attachments,
        })
        .await?;
        Ok(())
    }

    /// Sends a message to the CEO, answering `in_reply_to` if it is one of its questions.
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

    /// Sends a message with the builder's pick for the chief: `None` leaves the project's pick
    /// as it is, and a pick with neither a model nor an effort sets it back to Auto.
    pub async fn send_chat_with(
        &self,
        project: ProjectId,
        body: impl Into<String>,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        pick: Option<x100_core::message::ChatPick>,
    ) -> Result<MessageId, ClientError> {
        let sent = self
            .request(SendChat {
                project,
                body: body.into(),
                attachments,
                in_reply_to,
                pick,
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

pub mod questions;
