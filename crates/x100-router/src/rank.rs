use x100_core::capacity::Priority;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::money::Percent;
use x100_core::run::RunPurpose;
use x100_core::settings::DaemonSettings;

use crate::choose::Need;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Leaf,
    Delegator,
    Lead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rank {
    pub in_flight: bool,
    pub role: Role,
    pub priority: Priority,
}

impl Rank {
    pub fn stops_at(&self, settings: &DaemonSettings) -> Percent {
        match (self.in_flight, self.role) {
            (true, _) => Percent::ALL,
            (false, Role::Lead | Role::Delegator) => settings.lead_and_delegators_below,
            (false, Role::Leaf) => settings.new_work_below,
        }
    }
}

fn role(project: &ProjectState, agent: AgentId) -> Role {
    match (project.is_lead(agent), project.delegates(agent)) {
        (true, _) => Role::Lead,
        (false, true) => Role::Delegator,
        (false, false) => Role::Leaf,
    }
}

pub fn rank(project: &ProjectState, need: &Need) -> Rank {
    let task = need.task_in(project);
    let begun = task.is_some_and(|t| {
        t.progress.is_some()
            || need
                .warm
                .as_ref()
                .is_some_and(|w| w.carried.contains(&t.task.id))
    });
    Rank {
        in_flight: need.in_flight || begun || need.purpose == RunPurpose::Review,
        role: role(project, need.agent),
        priority: task.map_or(Priority::Normal, |t| t.priority),
    }
}
