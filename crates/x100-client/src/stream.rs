use tokio::sync::mpsc;
use x100_core::terminal::{Chunk, TermPos};
use x100_core::thread::{Cursor, Row};
use x100_core::transcript::{Entry, Pos};

use crate::Cmd;

pub type TranscriptStream = Follow<Pos, Entry>;

pub type ThreadStream = Follow<Cursor, Row>;

pub type TerminalStream = Follow<TermPos, Chunk>;

pub struct Follow<P, T> {
    id: u64,
    items: mpsc::UnboundedReceiver<(P, T)>,
    cmds: mpsc::UnboundedSender<Cmd>,
}

impl<P, T> Follow<P, T> {
    pub(crate) fn new(
        id: u64,
        items: mpsc::UnboundedReceiver<(P, T)>,
        cmds: mpsc::UnboundedSender<Cmd>,
    ) -> Self {
        Self { id, items, cmds }
    }

    pub async fn next_batch(&mut self, batch: &mut Vec<(P, T)>) -> usize {
        self.items.recv_many(batch, 128).await
    }

    pub async fn next(&mut self) -> Option<(P, T)> {
        self.items.recv().await
    }
}

impl<P, T> Drop for Follow<P, T> {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Unfollow(self.id));
    }
}
