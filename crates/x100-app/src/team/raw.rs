use gpui::{Context, Entity, Subscription, Task};
use x100_client::ClientError;
use x100_core::id::DriverId;
use x100_core::terminal::{Chunk, ChunkKind};
use x100_proto::ErrorCode;

use crate::term::TerminalView;

pub const DEFAULT_SIZE: (usize, usize) = (100, 40);

pub struct Raw {
    pub driver: DriverId,
    pub view: Entity<TerminalView>,
    pub state: RawState,
    pub _follow: Task<()>,
    pub _pane: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawState {
    Opening,
    Following,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawShown {
    pub driver: DriverId,
    pub state: RawState,
    pub text: String,
    pub screen: Vec<String>,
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
