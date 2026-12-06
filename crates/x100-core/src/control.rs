use serde::{Deserialize, Serialize};

use crate::id::{AgentId, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopTarget {
    Task(TaskId),
    Agent(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stop {
    pub target: StopTarget,
    pub agents: Vec<AgentId>,
    pub tasks: Vec<TaskId>,
}
