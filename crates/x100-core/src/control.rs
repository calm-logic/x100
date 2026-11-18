//! The builder's own controls over a project's work: pausing the whole project, and stopping a
//! task or an agent. No agent tool reaches them; only the builder's requests do.
//!
//! A pause is a fact of the project: while it holds, no turn starts and no driver is started,
//! and the jobs that could start one wait. A stop is a fact of the work it names: the agents it
//! holds start no turn until the builder starts it again, and every task it covers says so.

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, TaskId};

/// What the builder stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopTarget {
    /// A task and its whole branch of the tree.
    Task(TaskId),
    /// An agent, with every task it holds and their branches.
    Agent(AgentId),
}

/// A stop as it was recorded: what the builder named, and every agent and task it holds, worked
/// out when it was asked so that the tree changing later does not change what was stopped.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stop {
    pub target: StopTarget,
    /// The agents that start no turn while it holds: the assignee of every task in progress it
    /// covers, and the agent named, if it names one.
    pub agents: Vec<AgentId>,
    /// The tasks in progress it covers, the one named first.
    pub tasks: Vec<TaskId>,
}
