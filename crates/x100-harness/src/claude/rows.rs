use serde_json::Value;

use crate::output::ConnectionOutput;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Said {
    Text(String),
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
    Input(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    pub source: Option<String>,
    pub said: Said,
}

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

pub(crate) fn output(
    said: Said,
    parent: Option<String>,
    source: Option<String>,
) -> ConnectionOutput {
    let output = match said {
        Said::Text(t) => ConnectionOutput::Text(t),
        Said::Thinking(t) => ConnectionOutput::Thinking(t),
        Said::Input(t) => ConnectionOutput::Input(t),
        Said::Call { id, name, input } => ConnectionOutput::ToolCall { id, name, input },
        Said::Result {
            id,
            output,
            is_error,
        } => ConnectionOutput::ToolResult {
            id,
            output,
            is_error,
        },
    };
    output.placed(parent, source)
}
