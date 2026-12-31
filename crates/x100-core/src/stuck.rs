use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, TaskId};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckWork {
    Review {
        task: TaskId,
        failed: bool,
        since: Timestamp,
    },
    Room {
        agent: AgentId,
        held: bool,
        since: Timestamp,
    },
    Open {
        tasks: Vec<TaskId>,
        since: Timestamp,
    },
    Gone {
        task: TaskId,
        agent: AgentId,
        retired: bool,
        since: Timestamp,
    },
    Unreported {
        task: TaskId,
        since: Timestamp,
    },
    LastPart {
        task: TaskId,
        since: Timestamp,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckKey {
    Review(TaskId),
    Room(AgentId),
    Open,
    Gone(TaskId),
    Unreported(TaskId),
    LastPart(TaskId),
}

impl StuckWork {
    pub fn key(&self) -> StuckKey {
        match self {
            StuckWork::Review { task, .. } => StuckKey::Review(*task),
            StuckWork::Room { agent, .. } => StuckKey::Room(*agent),
            StuckWork::Open { .. } => StuckKey::Open,
            StuckWork::Gone { task, .. } => StuckKey::Gone(*task),
            StuckWork::Unreported { task, .. } => StuckKey::Unreported(*task),
            StuckWork::LastPart { task, .. } => StuckKey::LastPart(*task),
        }
    }

    pub fn is_only_for_the_running_turn(&self) -> bool {
        matches!(
            self,
            StuckWork::Unreported { .. } | StuckWork::LastPart { .. }
        )
    }

    pub fn since(&self) -> Timestamp {
        match self {
            StuckWork::Review { since, .. }
            | StuckWork::Room { since, .. }
            | StuckWork::Open { since, .. }
            | StuckWork::Gone { since, .. }
            | StuckWork::Unreported { since, .. }
            | StuckWork::LastPart { since, .. } => *since,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckTold {
    pub at: Timestamp,
    pub keys: BTreeSet<StuckKey>,
}
