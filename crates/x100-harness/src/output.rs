use serde::{Deserialize, Serialize};
use serde_json::Value;
use x100_core::capacity::UsageWindow;
use x100_core::id::InboxItemId;
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Usage};
use x100_core::run::{ContextFill, Failure};
use x100_core::terminal::Chunk;
use x100_core::thread::SubEvent;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionOutput {
    Text(String),
    Thinking(String),
    Input(String),
    InputConfirmed(String),
    SteerReady(u32),
    SteerRefused {
        turn: u32,
        items: Vec<InboxItemId>,
    },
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
    ModelRequest,
    CompactionBoundary(String),
    PermissionRequest(PermissionRequest),
    Spent(Spent),
    Context(ContextFill),
    Usage(Vec<UsageWindow>),
    TurnEnded(TurnEnd),
    BackgroundWork,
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
    pub fn accepts_prompt(&self) -> bool {
        match self {
            ConnectionOutput::Placed { output, .. } => output.accepts_prompt(),
            ConnectionOutput::InputConfirmed(_)
            | ConnectionOutput::Text(_)
            | ConnectionOutput::Thinking(_)
            | ConnectionOutput::Subagent { .. }
            | ConnectionOutput::ToolCall { .. }
            | ConnectionOutput::ToolResult { .. }
            | ConnectionOutput::Command { .. }
            | ConnectionOutput::FileChange { .. }
            | ConnectionOutput::PermissionRequest(_)
            | ConnectionOutput::Spent(_)
            | ConnectionOutput::TurnEnded(TurnEnd::Completed) => true,
            ConnectionOutput::Input(_)
            | ConnectionOutput::SteerReady(_)
            | ConnectionOutput::SteerRefused { .. }
            | ConnectionOutput::ModelChanged { .. }
            | ConnectionOutput::CaptureGap(_)
            | ConnectionOutput::ModelRequest
            | ConnectionOutput::CompactionBoundary(_)
            | ConnectionOutput::Context(_)
            | ConnectionOutput::Usage(_)
            | ConnectionOutput::TurnEnded(TurnEnd::Interrupted)
            | ConnectionOutput::BackgroundWork
            | ConnectionOutput::Compacted
            | ConnectionOutput::Warning(_)
            | ConnectionOutput::Terminal(_)
            | ConnectionOutput::Failed(_) => false,
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_accepted_by_a_confirmation_or_the_turns_first_work_and_nothing_else() {
        let confirmed = ConnectionOutput::InputConfirmed("go".into()).placed(None, None);
        assert!(confirmed.accepts_prompt());
        assert!(ConnectionOutput::Text("on it".into()).accepts_prompt());
        assert!(ConnectionOutput::TurnEnded(TurnEnd::Completed).accepts_prompt());
        let silent = [
            ConnectionOutput::SteerReady(1),
            ConnectionOutput::Input("go".into()),
            ConnectionOutput::Warning("slow".into()),
            ConnectionOutput::TurnEnded(TurnEnd::Interrupted),
            ConnectionOutput::Failed(Failure::StreamBroke),
            ConnectionOutput::Context(ContextFill { used: 1, window: 2 }),
        ];
        assert!(silent.iter().all(|o| !o.accepts_prompt()));
    }
}
