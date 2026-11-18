//! Which work runs first when capacity is short, and how much of a usage window each kind may use.
//!
//! A [`Rank`] orders the queue: work in flight before new work, then the chief before the leads
//! before the workers, then what the delegator marked urgent before normal before later, then the
//! project's own work before the lab's. Ties go to whichever waited longer, which the caller knows.
//!
//! The rank also says where a usage window stops this work from starting: new work below the chief
//! and the leads stops at the daemon's `new_work_below`, the chief and the leads at
//! `chief_and_leads_below`, and work in flight only when the window is spent. So a nearly spent
//! window keeps its last share for what is already running and for the agents that coordinate.

use x100_core::agent::Position;
use x100_core::capacity::Priority;
use x100_core::driver::Purpose;
use x100_core::fold::ProjectState;
use x100_core::money::Percent;
use x100_core::settings::DaemonSettings;

use crate::choose::Need;

/// An agent's place in the team, for the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Worker,
    Lead,
    Chief,
}

/// An agent's place in the queue for its next turn. A greater rank goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rank {
    /// Its current task is already begun: a turn of it has run, or a progress note was written,
    /// or the driver that carried it ended mid-task.
    pub in_flight: bool,
    pub role: Role,
    pub priority: Priority,
    /// Project work, not a lab run.
    pub work: bool,
}

impl Rank {
    /// The share of a usage window at which this work stops starting.
    pub fn stops_at(&self, settings: &DaemonSettings) -> Percent {
        match (self.in_flight, self.role) {
            (true, _) => Percent::ALL,
            (false, Role::Chief | Role::Lead) => settings.chief_and_leads_below,
            (false, Role::Worker) => settings.new_work_below,
        }
    }
}

/// `need`'s rank in `project`. An agent no longer on the team ranks as new work by a worker.
pub fn rank(project: &ProjectState, need: &Need) -> Rank {
    let role = project
        .project()
        .and_then(|p| p.team.position(need.agent))
        .map_or(Role::Worker, |p| match p {
            Position::Ceo { .. } => Role::Chief,
            Position::Lead { .. } => Role::Lead,
            Position::Worker { .. } => Role::Worker,
        });
    let task = project.current_task(need.agent);
    let begun = task.is_some_and(|t| {
        t.progress.is_some()
            || need
                .warm
                .as_ref()
                .is_some_and(|w| w.carried.contains(&t.task.id))
    });
    Rank {
        in_flight: need.in_flight || begun,
        role,
        priority: task.map_or(Priority::Normal, |t| t.priority),
        work: matches!(need.purpose, Purpose::Work),
    }
}
