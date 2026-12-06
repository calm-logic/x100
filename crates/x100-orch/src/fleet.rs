//! The room live drivers take on the machine and on provider logins, for every project at once.
//!
//! A machine's cap and a login's cap count the drivers of every project, so each project's turn
//! loop allocates under one lock here: two projects can never both take the last room. A driver's
//! room is taken when the router picks it and given back when its task ends, however it ends. The
//! log shows the same drivers as live, since drivers do not outlive the daemon.
//!
//! Each project's loop also says here who its chief and leads are and which logins it may run on,
//! so a login keeps a slot for each of them without a live driver, whichever project's worker asks.
//!
//! The tries of blocked harnesses are kept here too ([`crate::retry`]), so the one driver that may
//! try a harness is chosen under the same lock as its room, and no two projects both take it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use x100_core::id::{AgentId, DriverId, HarnessId, ProjectId};
use x100_core::time::Clock;
use x100_router::{Managers, Occupancy, Slot};

use crate::retry::{Block, Schedule};

/// The room one live driver takes, and whose driver it is.
struct Held {
    slot: Slot,
    project: ProjectId,
    agent: AgentId,
}

#[derive(Default)]
struct Room {
    slots: BTreeMap<DriverId, Held>,
    managers: BTreeMap<ProjectId, Managers>,
    retries: Schedule,
}

/// A driver the router picked: its room, and the harness it runs on.
pub(crate) struct Taken {
    pub driver: DriverId,
    pub slot: Slot,
    pub harness: HarnessId,
}

pub(crate) struct Fleet {
    clock: Arc<dyn Clock>,
    room: Mutex<Room>,
    /// Bumped whenever room frees or the daemon changes something that could let a waiting agent
    /// find a driver, so every project's loop tries its waiting agents again.
    changed: watch::Sender<u64>,
}

impl Fleet {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            room: Mutex::new(Room::default()),
            changed: watch::channel(0).0,
        }
    }

    /// Runs `decide` over the room in use, and takes the room it returns for `agent` of
    /// `project`, under one lock. Blocks while another project allocates. A driver taken on a
    /// blocked harness whose try is due is that try.
    pub fn allocate<R>(
        &self,
        project: ProjectId,
        agent: AgentId,
        decide: impl FnOnce(&Occupancy) -> (R, Option<Taken>),
    ) -> R {
        let now = self.clock.now();
        let mut room = self.room.lock().expect("fleet lock");
        let mut occupancy = Occupancy::default();
        for harness in room.retries.due(now) {
            occupancy.allow_trial(harness);
        }
        for held in room.slots.values() {
            occupancy.take(&held.slot);
        }
        for (p, managers) in &room.managers {
            occupancy.keep_for(managers, |a| {
                room.slots.values().any(|h| h.project == *p && h.agent == a)
            });
        }
        let (r, taken) = decide(&occupancy);
        if let Some(Taken {
            driver,
            slot,
            harness,
        }) = taken
        {
            room.retries.started(harness, driver, now);
            room.slots.insert(
                driver,
                Held {
                    slot,
                    project,
                    agent,
                },
            );
        }
        r
    }

    /// Records `project`'s chief and leads and the logins it may run on, as its loop sees them
    /// now. A change can free a slot a worker waits for, so every loop tries again.
    pub fn managers(&self, project: ProjectId, managers: Managers) {
        let old = self
            .room
            .lock()
            .expect("fleet lock")
            .managers
            .insert(project, managers.clone());
        if old.is_some_and(|old| old != managers) {
            self.changed();
        }
    }

    /// Forgets a project that is no longer attached.
    pub fn forget(&self, project: ProjectId) {
        let had = self
            .room
            .lock()
            .expect("fleet lock")
            .managers
            .remove(&project)
            .is_some();
        if had {
            self.changed();
        }
    }

    /// `driver`, if it was a try, ended without a completed turn, though it may still hold room.
    pub(crate) fn try_ended(&self, driver: DriverId) {
        let now = self.clock.now();
        self.room
            .lock()
            .expect("fleet lock")
            .retries
            .ended(driver, now);
    }

    /// Gives the room `from` holds to `to`, which runs on the same harness and machine: an
    /// agent's driver on its next task takes it over from the one it carries on from, so no other
    /// start can take it in between.
    pub fn hand_over(&self, from: DriverId, to: DriverId) -> bool {
        let mut room = self.room.lock().expect("fleet lock");
        match room.slots.remove(&from) {
            Some(held) => {
                room.slots.insert(to, held);
                true
            }
            None => false,
        }
    }

    pub fn release(&self, driver: DriverId) {
        let now = self.clock.now();
        let freed = {
            let mut room = self.room.lock().expect("fleet lock");
            room.retries.ended(driver, now);
            room.slots.remove(&driver).is_some()
        };
        if freed {
            self.changed();
        }
    }

    /// Brings the tries of blocked harnesses in line with `blocks`, the log's, and wakes every
    /// project's loop when a try fell due.
    pub fn retry(&self, blocks: Vec<Block>) {
        let now = self.clock.now();
        let due = self
            .room
            .lock()
            .expect("fleet lock")
            .retries
            .tick(blocks, now);
        if due {
            self.changed();
        }
    }

    /// How many drivers hold room on `machine`.
    pub fn live_on(&self, machine: x100_core::id::MachineId) -> u32 {
        let room = self.room.lock().expect("fleet lock");
        let n = room
            .slots
            .values()
            .filter(|h| h.slot.machine == machine)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    pub fn changed(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use x100_core::harness::Login;
    use x100_core::id::MachineId;

    use super::*;

    fn login() -> Login {
        Login("/home/builder/.claude".into())
    }

    fn on_login() -> Slot {
        Slot {
            machine: MachineId::from_u128(1),
            login: Some(login()),
        }
    }

    fn taken(driver: DriverId) -> Taken {
        Taken {
            driver,
            slot: on_login(),
            harness: HarnessId::from_u128(1),
        }
    }

    /// What `fleet` keeps on the login, as an allocation that takes nothing sees it.
    fn kept(fleet: &Fleet) -> u32 {
        fleet.allocate(ProjectId::from_u128(9), AgentId::from_u128(9), |o| {
            (o.kept_on(&login()), None)
        })
    }

    /// A slot is kept for each chief and lead a project names until one of its own drivers
    /// holds room, whichever project takes room in between, and the project's leaving gives
    /// them all back.
    #[test]
    fn a_login_keeps_a_slot_for_each_manager_until_its_driver_holds_room() {
        let fleet = Fleet::new(Arc::new(x100_core::time::FakeClock::new(
            x100_core::time::Timestamp::from_millis(0),
        )));
        let (ours, theirs) = (ProjectId::from_u128(1), ProjectId::from_u128(2));
        let (chief, lead, worker) = (
            AgentId::from_u128(1),
            AgentId::from_u128(2),
            AgentId::from_u128(3),
        );
        fleet.managers(
            ours,
            Managers {
                agents: BTreeSet::from([chief, lead]),
                logins: BTreeSet::from([login()]),
            },
        );
        assert_eq!(kept(&fleet), 2);
        // Another project's agent with the same id holds room: ours still has no driver.
        let theirs_driver = DriverId::from_u128(10);
        fleet.allocate(theirs, lead, |_| ((), Some(taken(theirs_driver))));
        let ours_worker = DriverId::from_u128(11);
        fleet.allocate(ours, worker, |_| ((), Some(taken(ours_worker))));
        assert_eq!(kept(&fleet), 2);
        let ours_lead = DriverId::from_u128(12);
        fleet.allocate(ours, lead, |_| ((), Some(taken(ours_lead))));
        assert_eq!(kept(&fleet), 1);
        fleet.release(ours_lead);
        assert_eq!(kept(&fleet), 2);
        fleet.forget(ours);
        assert_eq!(kept(&fleet), 0);
    }
}
