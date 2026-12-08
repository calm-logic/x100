use std::path::{Path, PathBuf};

use x100_core::terminal::{Chunk, ChunkKind};
use x100_harness::terminal::Emulator;
use x100_harness::{ConnectionHandle, ConnectionOutput};

use super::{PATIENCE, next};

pub struct Watched {
    pub handle: ConnectionHandle,
    pub chunks: Vec<Chunk>,
}

impl Watched {
    pub fn new(handle: ConnectionHandle) -> Self {
        Self {
            handle,
            chunks: Vec::new(),
        }
    }

    pub async fn next(&mut self) -> Option<ConnectionOutput> {
        loop {
            match next(&mut self.handle).await? {
                ConnectionOutput::Terminal(chunk) => self.chunks.push(chunk),
                other => return Some(other),
            }
        }
    }

    pub async fn until_end(&mut self) -> Vec<ConnectionOutput> {
        let mut seen = Vec::new();
        while let Some(out) = self.next().await {
            let end = matches!(
                out,
                ConnectionOutput::TurnEnded(_)
                    | ConnectionOutput::Compacted
                    | ConnectionOutput::Failed(_)
            );
            seen.push(out);
            if end {
                return seen;
            }
        }
        seen
    }

    pub async fn until(
        &mut self,
        wanted: impl Fn(&ConnectionOutput) -> bool,
    ) -> Vec<ConnectionOutput> {
        let mut seen = Vec::new();
        loop {
            let out = self.next().await.unwrap_or_else(|| {
                panic!("the stream ended before the output wanted; saw {seen:#?}")
            });
            let done = wanted(&out);
            seen.push(out);
            if done {
                return seen;
            }
        }
    }

    pub async fn until_screen_shows(&mut self, text: &str) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !self.replay().contains(text) {
            let out = tokio::time::timeout_at(deadline, self.handle.next())
                .await
                .unwrap_or_else(|_| panic!("the screen never showed {text:?}:\n{}", self.replay()))
                .expect("the stream ended");
            match out {
                ConnectionOutput::Terminal(chunk) => self.chunks.push(chunk),
                other => panic!("expected only terminal output while waiting, got {other:?}"),
            }
        }
    }

    pub fn drain(&mut self) -> Vec<ConnectionOutput> {
        let mut other = Vec::new();
        while let Some(out) = self.handle.try_next() {
            match out {
                ConnectionOutput::Terminal(chunk) => self.chunks.push(chunk),
                out => other.push(out),
            }
        }
        other
    }

    pub fn replay(&self) -> String {
        Emulator::replay(&self.chunks)
            .expect("a recording starts with its size")
            .text()
    }

    pub async fn assert_replay_matches(&mut self) {
        let (at, live) = self
            .handle
            .control()
            .screen()
            .await
            .expect("a terminal connection has a screen");
        let other = self.drain();
        assert!(other.is_empty(), "unexpected output: {other:#?}");
        assert!(
            matches!(self.chunks[0].what, ChunkKind::Resize { .. }),
            "the recording starts with its size"
        );
        let upto = usize::try_from(at.0).unwrap();
        let replayed = Emulator::replay(&self.chunks[..upto]).unwrap().text();
        assert_eq!(replayed, live, "the recording replays to the live screen");
        assert!(!live.trim().is_empty(), "the screen shows something");
    }
}

pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().to_owned());
            }
        }
    }
    found.sort();
    found
}
