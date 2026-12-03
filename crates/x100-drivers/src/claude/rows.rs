//! Claude Code's messages as blocks, as they come in a session file's rows and in stream-json
//! messages, which share their shape: `type`, a `uuid`, and `message.content` holding the blocks.
//!
//! A row holds one block, and several rows share the message id of the request they came from,
//! so a row's own `uuid` and its block's place in it are what tell one block from another.
//! What a block is, here, is only what a thread shows: text, the thinking Claude Code shows, a
//! call and its result, and what a subagent was given. A `redacted_thinking` block, whose content
//! is encrypted, a `thinking` block's signature, and every kind of row that is not a message are
//! never read.

use serde_json::Value;

use crate::output::DriverOutput;

/// What a block of an assistant row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Said {
    Text(String),
    /// What the model shows of its thinking. A `redacted_thinking` block, whose content is
    /// encrypted, and the signature that comes with a `thinking` block, are never read.
    Thinking(String),
    Call {
        id: String,
        name: String,
        input: Value,
    },
    Result {
        id: String,
        output: String,
        is_error: bool,
    },
    /// What a subagent was given to do.
    Input(String),
}

/// One block of a row, with the id that tells it from every other block of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    /// `None` for a row with no id of its own, which cannot be told from itself read again.
    pub source: Option<String>,
    pub said: Said,
}

/// The blocks a row holds that a thread shows. `scope` is what the session's blocks are numbered
/// under: the session's id, and a subagent's id inside it. Claude Code's own notes (`isMeta`) and
/// every row that is not a message are passed over.
pub(crate) fn blocks(row: &Value, scope: &str) -> Vec<Block> {
    if row["isMeta"] == true {
        return Vec::new();
    }
    let kind = row["type"].as_str().unwrap_or_default();
    let message = &row["message"];
    let uuid = row["uuid"].as_str();
    let mut out = Vec::new();
    let mut push = |index: usize, said: Said| {
        let source = uuid.map(|uuid| format!("{scope}:{uuid}:{index}"));
        out.push(Block { source, said });
    };
    match (kind, &message["content"]) {
        ("user", Value::String(text)) if !text.is_empty() => push(0, Said::Input(text.clone())),
        ("user", Value::Array(parts)) => {
            for (i, part) in parts.iter().enumerate() {
                match part["type"].as_str() {
                    Some("tool_result") => push(
                        i,
                        Said::Result {
                            id: part["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                            output: tool_result_text(&part["content"]),
                            is_error: part["is_error"].as_bool().unwrap_or(false),
                        },
                    ),
                    Some("text") => {
                        if let Some(text) = part["text"].as_str().filter(|t| !t.is_empty()) {
                            push(i, Said::Input(text.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
        ("assistant", Value::Array(parts)) => {
            for (i, part) in parts.iter().enumerate() {
                match part["type"].as_str() {
                    Some("text") => {
                        if let Some(text) = part["text"].as_str().filter(|t| !t.is_empty()) {
                            push(i, Said::Text(text.to_owned()));
                        }
                    }
                    Some("thinking") => {
                        if let Some(text) = part["thinking"].as_str().filter(|t| !t.is_empty()) {
                            push(i, Said::Thinking(text.to_owned()));
                        }
                    }
                    Some("tool_use") => push(
                        i,
                        Said::Call {
                            id: part["id"].as_str().unwrap_or_default().to_owned(),
                            name: part["name"].as_str().unwrap_or_default().to_owned(),
                            input: part["input"].clone(),
                        },
                    ),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn tool_result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// One block as the output that records it. `parent` is the call of the subagent whose block it
/// is, and `source` is the block's own id.
pub(crate) fn output(said: Said, parent: Option<String>, source: Option<String>) -> DriverOutput {
    let output = match said {
        Said::Text(t) => DriverOutput::Text(t),
        Said::Thinking(t) => DriverOutput::Thinking(t),
        Said::Input(t) => DriverOutput::Input(t),
        Said::Call { id, name, input } => DriverOutput::ToolCall { id, name, input },
        Said::Result {
            id,
            output,
            is_error,
        } => DriverOutput::ToolResult {
            id,
            output,
            is_error,
        },
    };
    output.placed(parent, source)
}
