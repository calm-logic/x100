use serde::{Deserialize, Serialize};
use serde_json::Value;
use x100_core::capacity::UsageWindow;
use x100_core::driver::{ContextFill, Failure};
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Usage};
use x100_core::terminal::Chunk;
use x100_core::thread::SubEvent;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionOutput {
    Text(String),
    Thinking(String),
    Input(String),
    InputConfirmed(String),
    Subagent {
        call: String,
        event: SubEvent,
    },
    Placed {
        parent: Option<String>,
        source: Option<String>,
        #[serde(default)]
        streaming: bool,
        output: Box<ConnectionOutput>,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    Command {
        id: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i64>,
        #[serde(default)]
        is_error: bool,
    },
    FileChange {
        id: String,
        changes: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default)]
        is_error: bool,
    },
    ModelChanged {
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    CaptureGap(String),
    CompactionBoundary(String),
    PermissionRequest(PermissionRequest),
    Spent(Spent),
    Context(ContextFill),
    Usage(Vec<UsageWindow>),
    TurnEnded(TurnEnd),
    Compacted,
    Warning(String),
    Terminal(Chunk),
    Failed(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnEnd {
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spent {
    pub usage: Usage,
    pub cost: Money,
    pub basis: CostBasis,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PermissionId(pub String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: PermissionId,
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny { reason: String },
}

impl ConnectionOutput {
    pub fn placed(self, parent: Option<String>, source: Option<String>) -> ConnectionOutput {
        self.placed_streaming(parent, source, false)
    }

    pub fn placed_streaming(
        self,
        parent: Option<String>,
        source: Option<String>,
        streaming: bool,
    ) -> ConnectionOutput {
        ConnectionOutput::Placed {
            parent,
            source,
            streaming,
            output: Box::new(self),
        }
    }
}
