use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use x100_core::money::Usage;

use crate::claude::rows::{Block, Said, blocks};

pub(super) struct Tail {
    path: PathBuf,
    within: Option<PathBuf>,
    offset: u64,
    partial: Vec<u8>,
    opened: bool,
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

    pub fn opened(&self) -> bool {
        self.opened
    }

    pub fn grew(&self) -> bool {
        self.grew
    }

    pub fn pending(&self) -> bool {
        !self.partial.is_empty()
    }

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

pub(super) struct Transcript {
    tail: Tail,
    session: String,
    requests: Vec<(String, Usage)>,
}

#[derive(Debug, Default)]
pub(super) struct Rows {
    pub blocks: Vec<Block>,
}

impl Transcript {
    #[cfg(test)]
    pub fn new(path: PathBuf) -> Self {
        Self::of(path, None)
    }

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

    pub fn read(&mut self) -> Rows {
        let mut rows = Rows::default();
        let scope = format!("claude:{}", self.session);
        for row in self.tail.rows() {
            self.row(&row, &scope, &mut rows);
        }
        rows
    }

    fn row(&mut self, row: &Value, scope: &str, rows: &mut Rows) {
        if row["type"] != "assistant"
            || row["isSidechain"] == true
            || row["isMeta"] == true
            || row.get("agentId").is_some()
        {
            return;
        }
        let message = &row["message"];
        if let Some(id) = message["id"].as_str().filter(|_| !synthetic(row)) {
            let usage = usage(&message["usage"]);
            match self.requests.iter_mut().find(|(seen, _)| seen == id) {
                Some((_, last)) => *last = usage,
                None => self.requests.push((id.to_owned(), usage)),
            }
        }
        rows.blocks
            .extend(blocks(row, scope).into_iter().filter(|b| {
                matches!(
                    b.said,
                    Said::Text(_) | Said::Thinking(_) | Said::Call { .. }
                )
            }));
    }

    pub fn take_requests(&mut self) -> Vec<(String, Usage)> {
        std::mem::take(&mut self.requests)
    }

    pub fn charge_source(&self, request: &str) -> String {
        format!("claude:{}:usage:{request}", self.session)
    }
}

fn synthetic(row: &Value) -> bool {
    row["isVirtual"] == true || row["message"]["model"] == "<synthetic>"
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
        assert_eq!(got[0].source.as_deref(), Some("claude:s:u1:0"));
        assert_eq!(got[1].source.as_deref(), Some("claude:s:u1:2"));
    }

    #[test]
    fn a_synthetic_row_a_script_call_leaves_is_read_as_a_call_and_never_charged_as_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let rows = [
            serde_json::json!({ "type": "assistant", "uuid": "u1", "message": {
                "id": "msg_1", "model": "claude-sonnet-5-5",
                "content": [{ "type": "tool_use", "id": "toolu_1", "name": "REPL", "input": {} }],
                "usage": { "input_tokens": 2, "output_tokens": 9 } } }),
            serde_json::json!({ "type": "assistant", "uuid": "u2", "isVirtual": true, "message": {
                "id": "6f1c0b1e-0000-4000-8000-000000000001", "model": "<synthetic>",
                "content": [{ "type": "tool_use", "id": "repl_a", "name": "Bash", "input": {} }],
                "usage": { "input_tokens": 0, "output_tokens": 0 } } }),
            serde_json::json!({ "type": "assistant", "uuid": "u3", "message": {
                "id": "6f1c0b1e-0000-4000-8000-000000000002", "model": "<synthetic>",
                "content": [{ "type": "text", "text": "No response requested." }],
                "usage": { "input_tokens": 0, "output_tokens": 0 } } }),
            serde_json::json!({ "type": "assistant", "uuid": "u4", "message": {
                "id": "msg_2", "model": "claude-sonnet-5-5",
                "content": [{ "type": "text", "text": "done" }],
                "usage": { "input_tokens": 3, "output_tokens": 4 } } }),
        ];
        let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
        std::fs::write(&path, text).unwrap();
        let mut transcript = Transcript::new(path);
        let read = transcript.read();
        let calls: Vec<_> = read
            .blocks
            .iter()
            .filter_map(|b| match &b.said {
                Said::Call { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(calls, ["toolu_1", "repl_a"]);
        let charged: Vec<_> = transcript
            .take_requests()
            .into_iter()
            .map(|(id, usage)| (id, usage.input, usage.output))
            .collect();
        assert_eq!(
            charged,
            [("msg_1".to_owned(), 2, 9), ("msg_2".to_owned(), 3, 4)]
        );
    }
}
