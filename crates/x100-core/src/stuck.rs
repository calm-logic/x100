//! Work the watchdog found stuck, as its nudge to the manager who can act on it names it
//! ([`crate::inbox::InboxItem::Stuck`]), and what tells one piece of stuck work from another, so
//! the same set is not told twice within the daemon's window.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, TaskId};
use crate::time::Timestamp;

/// One piece of stuck work in a nudge, with since when it has been as it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckWork {
    /// A task the manager delegated was reported and is not reviewed: its report is failed, or
    /// nothing under it is still going. `since` is when it was reported.
    Review {
        task: TaskId,
        failed: bool,
        since: Timestamp,
    },
    /// Tasks given to one of the manager's workers wait in its queue, in the order they would
    /// be promoted, behind a worker that is full, stopped by the builder, or not finishing.
    /// `since` is when the one waiting longest went in.
    Queue {
        worker: AgentId,
        tasks: Vec<TaskId>,
        since: Timestamp,
    },
    /// One of the manager's reports waits for a driver, or is held after its drivers kept
    /// failing (`held`), since `since`.
    Driver {
        agent: AgentId,
        held: bool,
        since: Timestamp,
    },
    /// For the chief: tasks Open, with nobody assigned, past the daemon's threshold, in one
    /// batched triage nudge. `since` is when the one waiting longest was opened.
    Open {
        tasks: Vec<TaskId>,
        since: Timestamp,
    },
    /// For a task's reviewer: its assignee is gone, retired or stopped by the builder, so the
    /// task waits on nobody. Its status does not change: the reviewer, or the chief, reassigns it.
    Gone {
        task: TaskId,
        agent: AgentId,
        retired: bool,
        since: Timestamp,
    },
}

/// What a piece of stuck work is about, whatever its details now.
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

/// The last nudge a manager was given about stuck work: when, and what it named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckTold {
    pub at: Timestamp,
    pub keys: BTreeSet<StuckKey>,
}
