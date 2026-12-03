//! Reading Claude Code's session file as it grows. Each model request's assistant message is
//! written there with its tokens, so it is where a terminal driver's text, visible thinking and
//! usage come from. Tool calls and their results of the driver itself come from hooks instead,
//! which fire as they happen; a subagent's own calls and results come from its file, since that is
//! where Claude Code says which call spawned it ([`super::children`]).
//!
//! A file's rows are written one block to a row, and several rows share the message id of the
//! request they came from, so a row's own `uuid` and its block's place in it are what tell one
//! block from another.

use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use x100_core::money::Usage;

use crate::claude::rows::{Block, Said, blocks};

/// A file of JSON rows read as it grows, from where it was last read. The end of a row Claude
/// Code had not finished writing waits for the next read.
pub(super) struct Tail {
    path: PathBuf,
    /// The directory the file must be in, links resolved, when it is under one the agent writes.
    within: Option<PathBuf>,
    offset: u64,
    partial: Vec<u8>,
    /// The file has been opened at least once.
    opened: bool,
    /// The last read found bytes it had not read before.
    grew: bool,
}

impl Tail {
    pub fn new(path: PathBuf, within: Option<PathBuf>) -> Self {
        Self {
            path,
            within,
            offset: 0,
            partial: Vec::new(),
            opened: false,
            grew: false,
        }
    }

    /// Whether the file has ever been there to read.
    pub fn opened(&self) -> bool {
        self.opened
    }

    /// Whether the last read found anything new.
    pub fn grew(&self) -> bool {
        self.grew
    }

    /// Whether the end of a row is still being written.
    pub fn pending(&self) -> bool {
        !self.partial.is_empty()
    }

    /// The rows written since the last read, in order. A row that is not JSON is passed over.
    pub fn rows(&mut self) -> Vec<Value> {
        self.grew = false;
        if let Some(root) = &self.within
            && !self
                .path
                .canonicalize()
                .is_ok_and(|real| real.starts_with(root))
        {
            return Vec::new();
        }
        // Claude Code names the file, and in a sandbox the agent writes the directory it is in:
        // a link there is not followed, since it could name any file the daemon can read.
        let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(&self.path)
        else {
            return Vec::new();
        };
        self.opened = true;
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut added = Vec::new();
        if file.read_to_end(&mut added).is_err() {
            return Vec::new();
        }
        self.grew = !added.is_empty();
        self.offset += added.len() as u64;
        self.partial.extend_from_slice(&added);
        let Some(end) = self.partial.iter().rposition(|b| *b == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.partial.drain(..=end).collect();
        complete
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .collect()
    }
}

/// The driver's own session file: its text and thinking, and what each request cost.
pub(super) struct Transcript {
    tail: Tail,
    /// The id of the session, which a block's source is scoped to: a session resumed by a later
    /// driver writes the same file, and its older blocks are the same blocks.
    session: String,
    /// Each request since the last turn end, by message id, with its tokens as last written.
    requests: Vec<(String, Usage)>,
}

/// What the new rows of the file held.
#[derive(Debug, Default)]
pub(super) struct Rows {
    pub blocks: Vec<Block>,
}

impl Transcript {
    #[cfg(test)]
    pub fn new(path: PathBuf) -> Self {
        Self::of(path, None)
    }

    /// The file at `path`, read only while it is under `root` with every link resolved.
    pub fn within(path: PathBuf, root: &Path) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        Self::of(path, Some(root))
    }

    fn of(path: PathBuf, within: Option<PathBuf>) -> Self {
        let session = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        Self {
            tail: Tail::new(path, within),
            session,
            requests: Vec::new(),
        }
    }

    /// Reads the rows written since the last read.
    pub fn read(&mut self) -> Rows {
        let mut rows = Rows::default();
        let scope = format!("claude:{}", self.session);
        for row in self.tail.rows() {
            self.row(&row, &scope, &mut rows);
        }
        rows
    }

    fn row(&mut self, row: &Value, scope: &str, rows: &mut Rows) {
        // A subagent's rows, which older versions wrote here, and Claude Code's own notes are not
        // the agent's words. A subagent's file is read apart.
        if row["type"] != "assistant"
            || row["isSidechain"] == true
            || row["isMeta"] == true
            || row.get("agentId").is_some()
        {
            return;
        }
        let message = &row["message"];
        if let Some(id) = message["id"].as_str() {
            let usage = usage(&message["usage"]);
            match self.requests.iter_mut().find(|(seen, _)| seen == id) {
                Some((_, last)) => *last = usage,
                None => self.requests.push((id.to_owned(), usage)),
            }
        }
        // What the driver's own hooks report is theirs; only what it said is read here.
        rows.blocks.extend(
            blocks(row, scope)
                .into_iter()
                .filter(|b| matches!(b.said, Said::Text(_) | Said::Thinking(_))),
        );
    }

    /// The requests made since the last call, each with the id the model's provider gave it and
    /// its tokens, oldest first. A reader that starts at the top of a resumed session finds the
    /// requests of every turn before, so the id is what says one was charged already.
    pub fn take_requests(&mut self) -> Vec<(String, Usage)> {
        std::mem::take(&mut self.requests)
    }

    /// The id a request's charge is known by, scoped to the provider's session.
    pub fn charge_source(&self, request: &str) -> String {
        format!("claude:{}:usage:{request}", self.session)
    }
}

fn usage(usage: &Value) -> Usage {
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let written = n(&usage["cache_creation_input_tokens"]);
    let long = n(&usage["cache_creation"]["ephemeral_1h_input_tokens"]);
    Usage {
        input: n(&usage["input_tokens"]),
        output: n(&usage["output_tokens"]),
        cache_read: n(&usage["cache_read_input_tokens"]),
        cache_write_short: written.saturating_sub(long),
        cache_write_long: long,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn texts(rows: &Rows) -> Vec<&str> {
        rows.blocks
            .iter()
            .filter_map(|b| match &b.said {
                Said::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rows_are_read_as_they_are_written_and_a_request_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        let mut n = 0;
        let mut row = |id: &str, block: Value, output: u64| {
            n += 1;
            serde_json::json!({ "type": "assistant", "uuid": format!("u{n}"),
                "message": { "id": id, "content": [block],
                "usage": { "input_tokens": 10, "output_tokens": output, "cache_read_input_tokens": 3,
                    "cache_creation_input_tokens": 5, "cache_creation": { "ephemeral_1h_input_tokens": 2 } } } })
            .to_string()
        };
        let mut transcript = Transcript::new(path.clone());
        writeln!(
            file,
            "{}",
            row("m1", serde_json::json!({"type": "text", "text": "hi"}), 1)
        )
        .unwrap();
        write!(
            file,
            "{}",
            &row("m1", serde_json::json!({"type": "tool_use"}), 4)[..20]
        )
        .unwrap();
        let first = transcript.read();
        assert_eq!(texts(&first), ["hi"]);
        // Two rows of one request share its message id and are two blocks.
        writeln!(
            file,
            "{}",
            &row("m1", serde_json::json!({"type": "tool_use"}), 4)[20..]
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            row("m2", serde_json::json!({"type": "text", "text": "done"}), 7)
        )
        .unwrap();
        assert_eq!(texts(&transcript.read()), ["done"]);
        let requests = transcript.take_requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].0, "m1");
        assert_eq!(requests[0].1.output, 4);
        assert_eq!(requests[0].1.cache_write_short, 3);
        assert_eq!(requests[0].1.cache_write_long, 2);
        assert!(transcript.take_requests().is_empty());
    }

    #[test]
    fn a_thinking_block_is_read_and_a_sealed_one_never() {
        let row = serde_json::json!({ "type": "assistant", "uuid": "u1", "message": {
            "id": "m1", "content": [
                { "type": "thinking", "thinking": "SHOWN-SUMMARY", "signature": "SIG-NOT-STORED" },
                { "type": "redacted_thinking", "data": "SEALED-DATA" },
                { "type": "text", "text": "answer" },
            ] } });
        let got = blocks(&row, "claude:s");
        let said: Vec<_> = got.iter().map(|b| b.said.clone()).collect();
        assert_eq!(
            said,
            [
                Said::Thinking("SHOWN-SUMMARY".into()),
                Said::Text("answer".into())
            ]
        );
        let everything = format!("{got:?}");
        assert!(!everything.contains("SEALED") && !everything.contains("SIG-NOT"));
        // Each block has an id of its own, from its row and its place in it.
        assert_eq!(got[0].source.as_deref(), Some("claude:s:u1:0"));
        assert_eq!(got[1].source.as_deref(), Some("claude:s:u1:2"));
    }
}
