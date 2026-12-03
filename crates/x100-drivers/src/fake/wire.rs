//! The JSON lines between the fake harness's child and its driver.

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
    /// A subagent's doing under the call that spawned it.
    Child {
        call: String,
        what: ChildSaid,
        #[serde(default)]
        source: Option<String>,
    },
    /// What the harness says with its own id for it, such as a call read from a session file.
    Sourced {
        source: String,
        inner: Box<FromFake>,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
        /// A daemon tool call, which the driver makes for the fake and answers with
        /// [`ToFake::DaemonResult`]. The fake reports the result as a `ToolResult` once it has
        /// read it.
        daemon: bool,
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
    /// A charge the harness gives an id for.
    UsageFrom {
        usage: UsageSpec,
        source: String,
    },
    Context {
        used: u64,
    },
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
        /// Where and with what token the driver reaches the daemon's tools over MCP, as a real
        /// harness is told. The fake calls them through its driver; a script can read these.
        tools: Option<(String, String)>,
        /// Driver id, used to form a stable provider session id on fresh starts.
        driver: String,
        /// Provider session id to resume, if continuing an earlier driver.
        resume: Option<String>,
        /// Whether the caller requested extended prompt cache TTL.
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
