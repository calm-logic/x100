use serde::{Deserialize, Serialize};
use serde_json::Value;
use x100_core::capacity::UsageWindow;
use x100_core::driver::{ContextFill, Failure};
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Usage};
use x100_core::terminal::Chunk;
use x100_core::transcript::SubEvent;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverOutput {
    Text(String),
    Thinking(String),
    Input(String),
    Subagent {
        call: String,
        event: SubEvent,
    },
    Placed {
        parent: Option<String>,
        source: Option<String>,
        output: Box<DriverOutput>,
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

impl DriverOutput {
    pub fn placed(self, parent: Option<String>, source: Option<String>) -> DriverOutput {
        DriverOutput::Placed {
            parent,
            source,
            output: Box::new(self),
        }
    }
}
