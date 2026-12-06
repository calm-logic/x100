use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::id::{DriverId, InboxItemId, TaskId};
use crate::money::Usage;
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pos(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Timestamp,
    pub driver: DriverId,
    pub item: Item,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Seq>,
}

impl Entry {
    pub fn new(at: Timestamp, driver: DriverId, item: Item) -> Self {
        Self {
            at,
            driver,
            item,
            task: None,
            turn: None,
            parent: None,
            source: None,
            after: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    StartPack {
        text: String,
    },
    TurnStarted,
    Input {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inbox: Vec<InboxItemId>,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolCall {
        call: String,
        name: String,
        input: serde_json::Value,
    },
    ToolOutput {
        call: String,
        chunk: String,
    },
    ToolResult {
        call: String,
        output: String,
        is_error: bool,
    },
    Usage {
        usage: Usage,
    },
    TurnEnded {
        how: TurnEnd,
    },
    DriverChanged {
        from: Option<DriverId>,
    },
    Subagent {
        call: String,
        event: SubEvent,
    },
}

pub const UNATTRIBUTED_PREFIX: &str = "agent:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEvent {
    Started {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    Ended {
        how: SubEnd,
    },
    Partial {
        why: Partial,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEnd {
    Completed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    Failed {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Partial {
    SummaryOnly,
    Unattributed,
    Gap { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEnd {
    Completed,
    Failed { detail: String },
    Interrupted,
}
