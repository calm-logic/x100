//! Waits: an agent waiting on its inbox, with a deadline.
//!
//! A wait names nothing it waits for. An agent's part is done for now, and anything new in its
//! inbox wakes it: a report, a reply, a decision, a job, the end of a merge, a comment, or anything
//! else that reaches it. Each of those reaches the inbox by itself, so a wait on one of them would
//! only hide the others.
//!
//! A wait always has a deadline. A `wait` call without one gets the default, which is a setting,
//! before the wait is recorded, so no recorded wait can be open forever.

use serde::{Deserialize, Serialize};

use crate::agent::AgentEvent;
use crate::event::ProjectEvent;
use crate::id::{AgentId, JobId, WaitId};
use crate::job::JobEvent;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Wait {
    pub id: WaitId,
    pub deadline: Timestamp,
    /// The job that fires at the deadline.
    pub deadline_job: JobId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitEnd {
    /// Something reached the agent's inbox.
    Arrived,
    /// The deadline came first.
    Expired,
}

impl Wait {
    /// Whether `event` ends this wait of `agent`'s, and how. This is the one place that says which
    /// events end a wait, so the daemon and every client agree.
    pub fn ended_by(&self, agent: AgentId, event: &ProjectEvent) -> Option<WaitEnd> {
        match event {
            ProjectEvent::Job {
                job,
                event: JobEvent::Fired { .. },
            } if *job == self.deadline_job => Some(WaitEnd::Expired),
            ProjectEvent::Agent {
                agent: to,
                event: AgentEvent::Delivered { .. },
            } if *to == agent => Some(WaitEnd::Arrived),
            _ => None,
        }
    }
}
