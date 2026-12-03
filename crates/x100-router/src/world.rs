//! What a decision reads: the two folded states, and what only the running daemon knows.

use std::collections::{BTreeMap, BTreeSet};

use x100_core::agent::{AgentState, Position};
use x100_core::capacity::Room;
use x100_core::fold::{AgentRecord, DaemonState, ProjectState};
use x100_core::harness::Login;
use x100_core::id::{AgentId, HarnessId, MachineId};
use x100_core::time::Timestamp;

/// What this daemon can start: on which machine, and which harnesses. A harness the log remembers
/// but this run cannot start is not here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub machine: MachineId,
    pub harnesses: BTreeSet<HarnessId>,
}

/// The room a driver of `harness` takes on `machine`: the machine's cap always, and the cap of the
/// login its harness runs on, if it runs on one.
pub fn slot(daemon: &DaemonState, harness: HarnessId, machine: MachineId) -> Slot {
    Slot {
        machine,
        login: daemon.harness(harness).and_then(|h| h.login.clone()),
    }
}

/// The room one live driver takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Slot {
    pub machine: MachineId,
    pub login: Option<Login>,
}

/// The chief and the leads of one project, and the logins its allowed harnesses run on. Each of
/// them without a live driver keeps a slot on each of those logins, so a worker cannot take the
/// last room a manager needs to review and merge its work. A paused project's turns wait, and so
/// do those of an agent the builder stopped, so neither keeps anything. Nor does a manager with
/// nothing in reach: an idle project's chief and leads would otherwise hold back every other
/// project's workers on a shared login.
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

/// Whether a manager has work that will bring it a turn: it is working or waiting, or an item
/// waits in its inbox. One idle or planned with nothing given to it needs no slot yet.
fn has_work_in_reach(a: &AgentRecord) -> bool {
    matches!(a.state, AgentState::Working | AgentState::Waiting(_)) || !a.items.is_empty()
}

/// Live drivers across every project, by machine and by login, and the slots each login keeps for
/// managers without a driver. A machine's cap and a login's cap count drivers of every project,
/// so this is the daemon's, not one project's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Occupancy {
    machines: BTreeMap<MachineId, u32>,
    logins: BTreeMap<Login, u32>,
    kept: BTreeMap<Login, u32>,
    /// Blocked harnesses one driver may start on now, to try them again.
    trials: BTreeSet<HarnessId>,
}

impl Occupancy {
    /// Counted from the records: every live driver of every project in `states`, and every
    /// manager of theirs without one.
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

    /// Keeps a slot on each of `managers`' logins for each of them that `driving` says has no
    /// live driver.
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

    /// Lets one driver start on the blocked `harness`, whose try is due.
    pub fn allow_trial(&mut self, harness: HarnessId) {
        self.trials.insert(harness);
    }

    /// Whether a driver may start on the blocked `harness` to try it again.
    pub fn on_trial(&self, harness: HarnessId) -> bool {
        self.trials.contains(&harness)
    }

    /// The slots `login` keeps for managers without a live driver.
    pub fn kept_on(&self, login: &Login) -> u32 {
        self.kept.get(login).copied().unwrap_or(0)
    }
}

/// Everything a decision reads.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub daemon: &'a DaemonState,
    pub project: &'a ProjectState,
    pub installed: &'a Installed,
    pub occupancy: &'a Occupancy,
    pub now: Timestamp,
    /// The machine's free memory and disk, measured a moment ago. `None` when it could not be
    /// measured, which no floor refuses.
    pub room: Option<Room>,
}
