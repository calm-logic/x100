//! A terminal driver's raw terminal, for debugging and for what its program showed only on its
//! screen: a prompt or a dialog that no row of its session holds, so no thread does either.
//!
//! The daemon records the terminal and the sizes it was drawn at; this replays it from its first
//! chunk and follows it live. A live driver's program is asked to draw at the pane's size.

use gpui::{Context, Entity, Subscription, Task};
use x100_client::ClientError;
use x100_core::id::DriverId;
use x100_core::terminal::{Chunk, ChunkKind};
use x100_proto::ErrorCode;

use crate::term::TerminalView;

/// Until a terminal's first chunk gives its size: the size the daemon starts terminals at.
pub const DEFAULT_SIZE: (usize, usize) = (100, 40);

pub struct Raw {
    pub driver: DriverId,
    pub view: Entity<TerminalView>,
    /// Waiting for the daemon to take the subscription, following, or told there is nothing to
    /// follow.
    pub state: RawState,
    pub _follow: Task<()>,
    pub _pane: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawState {
    Opening,
    Following,
    /// The daemon will not show this driver's terminal, in words.
    Refused(String),
}

/// What a raw terminal shows, as tests read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawShown {
    pub driver: DriverId,
    pub state: RawState,
    /// Every line the terminal holds, scrollback included.
    pub text: String,
    /// The screen's rows, the program's box included.
    pub screen: Vec<String>,
    /// The rows the pane draws: the screen without its program's box.
    pub painted: Vec<String>,
}

impl Raw {
    pub fn shown(&self, cx: &gpui::App) -> RawShown {
        let view = self.view.read(cx);
        RawShown {
            driver: self.driver,
            state: self.state.clone(),
            text: view.grid().all_text(),
            screen: view.grid().screen_text(),
            painted: view.shown_text(),
        }
    }
}

pub fn feed(v: &mut TerminalView, chunk: Chunk, cx: &mut Context<TerminalView>) {
    match chunk.what {
        ChunkKind::Resize { cols, rows } => v.resize(cols.into(), rows.into(), cx),
        ChunkKind::Output { bytes } => v.feed(&bytes.0, cx),
    }
}

pub fn refusal(e: &ClientError) -> String {
    match e {
        ClientError::Rpc(r) if r.code == ErrorCode::NotFound => {
            "This run has no terminal to show.".into()
        }
        e => format!("The terminal could not be followed ({e})."),
    }
}
