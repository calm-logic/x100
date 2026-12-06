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
    pub deadline_job: JobId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitEnd {
    Arrived,
    Expired,
}

impl Wait {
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
