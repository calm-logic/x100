use std::collections::{BTreeMap, BTreeSet};

use x100_core::agent::{AgentState, Position};
use x100_core::capacity::Room;
use x100_core::fold::{AgentRecord, DaemonState, ProjectState};
use x100_core::harness::Login;
use x100_core::id::{AgentId, HarnessId, MachineId};
use x100_core::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub machine: MachineId,
    pub harnesses: BTreeSet<HarnessId>,
}

pub fn slot(daemon: &DaemonState, harness: HarnessId, machine: MachineId) -> Slot {
    Slot {
        machine,
        login: daemon.harness(harness).and_then(|h| h.login.clone()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Slot {
    pub machine: MachineId,
    pub login: Option<Login>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Managers {
    pub agents: BTreeSet<AgentId>,
    pub logins: BTreeSet<Login>,
}

impl Managers {
    pub fn of(project: &ProjectState, daemon: &DaemonState) -> Self {
        let Some(p) = project.project().filter(|_| !project.is_paused()) else {
            return Managers::default();
        };
        let agents = p
            .team
            .members()
            .filter(|(id, position)| {
                matches!(position, Position::Ceo { .. } | Position::Lead { .. })
                    && !p.team.is_retired(*id)
                    && project.stop_holding(*id).is_none()
                    && project.agent(*id).is_some_and(has_work_in_reach)
            })
            .map(|(id, _)| id)
            .collect();
        let logins = p
            .settings
            .allowed
            .iter()
            .filter_map(|h| daemon.harness(*h)?.login.clone())
            .collect();
        Managers { agents, logins }
    }
}

fn has_work_in_reach(a: &AgentRecord) -> bool {
    matches!(a.state, AgentState::Working | AgentState::Waiting(_)) || !a.items.is_empty()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Occupancy {
    machines: BTreeMap<MachineId, u32>,
    logins: BTreeMap<Login, u32>,
    kept: BTreeMap<Login, u32>,
    trials: BTreeSet<HarnessId>,
}

impl Occupancy {
    pub fn count<'a>(
        states: impl IntoIterator<Item = &'a ProjectState>,
        daemon: &DaemonState,
    ) -> Self {
        let mut o = Occupancy::default();
        for s in states {
            for d in s.live_drivers() {
                o.take(&slot(daemon, d.driver.harness, d.driver.machine));
            }
            let driving: BTreeSet<AgentId> = s.live_drivers().map(|d| d.driver.agent).collect();
            o.keep_for(&Managers::of(s, daemon), |a| driving.contains(&a));
        }
        o
    }

    pub fn keep_for(&mut self, managers: &Managers, driving: impl Fn(AgentId) -> bool) {
        let without = managers.agents.iter().filter(|a| !driving(**a)).count();
        let without = u32::try_from(without).unwrap_or(u32::MAX);
        if without == 0 {
            return;
        }
        for login in &managers.logins {
            *self.kept.entry(login.clone()).or_default() += without;
        }
    }

    pub fn take(&mut self, slot: &Slot) {
        *self.machines.entry(slot.machine).or_default() += 1;
        if let Some(login) = &slot.login {
            *self.logins.entry(login.clone()).or_default() += 1;
        }
    }

    pub fn free(&mut self, slot: &Slot) {
        if let Some(n) = self.machines.get_mut(&slot.machine) {
            *n = n.saturating_sub(1);
        }
        if let Some(n) = slot.login.as_ref().and_then(|l| self.logins.get_mut(l)) {
            *n = n.saturating_sub(1);
        }
    }

    pub fn on_machine(&self, machine: MachineId) -> u32 {
        self.machines.get(&machine).copied().unwrap_or(0)
    }

    pub fn on_login(&self, login: &Login) -> u32 {
        self.logins.get(login).copied().unwrap_or(0)
    }

    pub fn allow_trial(&mut self, harness: HarnessId) {
        self.trials.insert(harness);
    }

    pub fn on_trial(&self, harness: HarnessId) -> bool {
        self.trials.contains(&harness)
    }

    pub fn kept_on(&self, login: &Login) -> u32 {
        self.kept.get(login).copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
pub struct World<'a> {
    pub daemon: &'a DaemonState,
    pub project: &'a ProjectState,
    pub installed: &'a Installed,
    pub occupancy: &'a Occupancy,
    pub now: Timestamp,
    pub room: Option<Room>,
}
