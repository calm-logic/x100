use serde::{Deserialize, Serialize};
use serde_json::Value;
use x100_core::effort::Effort;

use super::script::{FailKind, UsageSpec, WindowSpec};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FromFake {
    Ready {
        version: String,
        #[serde(default)]
        session: Option<String>,
    },
    InputConfirmed {
        text: String,
    },
    Text {
        text: String,
        #[serde(default)]
        source: Option<String>,
    },
    Thinking {
        text: String,
        #[serde(default)]
        source: Option<String>,
    },
    Child {
        call: String,
        what: ChildSaid,
        #[serde(default)]
        source: Option<String>,
    },
    Sourced {
        source: String,
        inner: Box<FromFake>,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
        daemon: bool,
        seen: bool,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    Permission {
        id: String,
        tool: String,
        input: Value,
    },
    Usage(UsageSpec),
    UsageFrom {
        usage: UsageSpec,
        source: String,
    },
    Request,
    Context {
        used: u64,
    },
    Background,
    Windows(Vec<WindowSpec>),
    TurnEnded {
        interrupted: bool,
    },
    Compacted,
    Error {
        detail: String,
        kind: FailKind,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChildSaid {
    Start { kind: String, description: String },
    Say(String),
    Think(String),
    End(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToFake {
    Start {
        start_pack: String,
        #[serde(default)]
        initial_context: String,
        model: String,
        effort: Effort,
        tools: Option<(String, String)>,
        lease: String,
        resume: Option<String>,
        long_cache: bool,
    },
    Turn {
        input: String,
    },
    Compact,
    Interrupt,
    DaemonResult {
        id: String,
        ok: bool,
        text: String,
    },
    PermissionAnswer {
        id: String,
        allow: bool,
        reason: String,
    },
}
