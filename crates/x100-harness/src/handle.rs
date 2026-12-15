use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use x100_core::id::InboxItemId;
use x100_core::terminal::TermPos;

use crate::output::{ConnectionOutput, Decision, PermissionId};
use crate::terminal::Size;
use crate::terminal::pty::Terminal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub version: String,
    pub warnings: Vec<String>,
    pub pid: u32,
    pub session: Option<String>,
}

#[derive(Debug)]
pub struct ConnectionHandle {
    pub(crate) info: ConnectionInfo,
    pub(crate) control: ConnectionControl,
    pub(crate) output: mpsc::UnboundedReceiver<ConnectionOutput>,
}

impl ConnectionHandle {
    pub fn info(&self) -> &ConnectionInfo {
        &self.info
    }

    pub async fn next(&mut self) -> Option<ConnectionOutput> {
        self.output.recv().await
    }

    pub fn try_next(&mut self) -> Option<ConnectionOutput> {
        self.output.try_recv().ok()
    }

    pub fn control(&self) -> ConnectionControl {
        self.control.clone()
    }

    pub async fn turn(&self, input: impl Into<String>) -> Result<(), InputError> {
        self.control.turn(input).await
    }

    pub async fn stop(&self) {
        self.control.stop().await
    }
}

#[derive(Debug, Clone)]
pub struct ConnectionControl {
    pub(crate) commands: mpsc::UnboundedSender<Command>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    #[error("this harness cannot {0}")]
    Unsupported(&'static str),
    #[error("the connection is busy with a turn or a compaction")]
    Busy,
    #[error("the connection is not in a turn")]
    NotInTurn,
    #[error("no permission request {0:?} is waiting")]
    NoSuchRequest(PermissionId),
    #[error("the connection has stopped or failed")]
    Ended,
}

#[derive(Debug)]
pub(crate) enum Command {
    Turn(String, oneshot::Sender<Result<(), InputError>>),
    Steer(
        u32,
        Vec<InboxItemId>,
        String,
        oneshot::Sender<Result<(), InputError>>,
    ),
    Answer(
        PermissionId,
        Decision,
        oneshot::Sender<Result<(), InputError>>,
    ),
    Interrupt(oneshot::Sender<Result<(), InputError>>),
    Compact(oneshot::Sender<Result<(), InputError>>),
    Resize(Size, oneshot::Sender<Result<(), InputError>>),
    Screen(oneshot::Sender<(TermPos, String)>),
    Attach(Child, Terminal, oneshot::Sender<()>),
    CheckStall(oneshot::Sender<bool>),
    Settled(oneshot::Sender<()>),
    LastWords(oneshot::Sender<()>),
    Stop(oneshot::Sender<()>),
}

impl ConnectionControl {
    async fn ask(
        &self,
        make: impl FnOnce(oneshot::Sender<Result<(), InputError>>) -> Command,
    ) -> Result<(), InputError> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(make(tx))
            .map_err(|_| InputError::Ended)?;
        rx.await.unwrap_or(Err(InputError::Ended))
    }

    pub async fn turn(&self, input: impl Into<String>) -> Result<(), InputError> {
        let input = input.into();
        self.ask(|tx| Command::Turn(input, tx)).await
    }

    pub async fn steer(
        &self,
        turn: u32,
        items: Vec<InboxItemId>,
        text: String,
    ) -> Result<(), InputError> {
        self.ask(|tx| Command::Steer(turn, items, text, tx)).await
    }

    pub async fn answer(&self, id: PermissionId, decision: Decision) -> Result<(), InputError> {
        self.ask(|tx| Command::Answer(id, decision, tx)).await
    }

    pub async fn interrupt(&self) -> Result<(), InputError> {
        self.ask(Command::Interrupt).await
    }

    pub async fn compact(&self) -> Result<(), InputError> {
        self.ask(Command::Compact).await
    }

    pub async fn resize(&self, size: Size) -> Result<(), InputError> {
        self.ask(|tx| Command::Resize(size, tx)).await
    }

    pub async fn screen(&self) -> Option<(TermPos, String)> {
        let (tx, rx) = oneshot::channel();
        self.commands.send(Command::Screen(tx)).ok()?;
        rx.await.ok()
    }

    pub(crate) async fn attach(&self, child: Child, terminal: Terminal) -> Result<(), InputError> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Attach(child, terminal, tx))
            .map_err(|_| InputError::Ended)?;
        rx.await.map_err(|_| InputError::Ended)
    }

    pub async fn check_stall(&self) -> bool {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::CheckStall(tx)).is_err() {
            return true;
        }
        rx.await.unwrap_or(true)
    }

    pub async fn settled(&self) {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::Settled(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub async fn last_words(&self) {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::LastWords(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub async fn stop(&self) {
        let (tx, rx) = oneshot::channel();
        if self.commands.send(Command::Stop(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}
