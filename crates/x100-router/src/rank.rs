use x100_core::agent::Position;
use x100_core::capacity::Priority;
use x100_core::fold::ProjectState;
use x100_core::money::Percent;
use x100_core::settings::DaemonSettings;

use crate::choose::Need;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Worker,
    TeamLead,
    Chief,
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
            (false, Role::Chief | Role::TeamLead) => settings.chief_and_team_leads_below,
            (false, Role::Worker) => settings.new_work_below,
        }
    }
}

pub fn rank(project: &ProjectState, need: &Need) -> Rank {
    let role = project
        .project()
        .and_then(|p| p.team.position(need.agent))
        .map_or(Role::Worker, |p| match p {
            Position::Ceo { .. } => Role::Chief,
            Position::TeamLead { .. } => Role::TeamLead,
            Position::Worker { .. } => Role::Worker,
        });
    let task = need.task_in(project);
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
    }
}
