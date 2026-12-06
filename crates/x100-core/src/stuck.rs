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
    Queue {
        worker: AgentId,
        tasks: Vec<TaskId>,
        since: Timestamp,
    },
    Driver {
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckKey {
    Review(TaskId),
    Queue(AgentId),
    Driver(AgentId),
    Open,
    Gone(TaskId),
}

impl StuckWork {
    pub fn key(&self) -> StuckKey {
        match self {
            StuckWork::Review { task, .. } => StuckKey::Review(*task),
            StuckWork::Queue { worker, .. } => StuckKey::Queue(*worker),
            StuckWork::Driver { agent, .. } => StuckKey::Driver(*agent),
            StuckWork::Open { .. } => StuckKey::Open,
            StuckWork::Gone { task, .. } => StuckKey::Gone(*task),
        }
    }

    pub fn since(&self) -> Timestamp {
        match self {
            StuckWork::Review { since, .. }
            | StuckWork::Queue { since, .. }
            | StuckWork::Driver { since, .. }
            | StuckWork::Open { since, .. }
            | StuckWork::Gone { since, .. } => *since,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckTold {
    pub at: Timestamp,
    pub keys: BTreeSet<StuckKey>,
}
