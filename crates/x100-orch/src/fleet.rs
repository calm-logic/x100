use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use x100_core::id::{AgentId, HarnessId, ProjectId};
use x100_core::run::Lease;
use x100_core::time::Clock;
use x100_router::{Delegators, Occupancy, Slot};

use crate::retry::{Block, Schedule};

struct Held {
    slot: Slot,
    project: ProjectId,
    agent: AgentId,
}

#[derive(Default)]
struct Room {
    slots: BTreeMap<Lease, Held>,
    delegators: BTreeMap<ProjectId, Delegators>,
    retries: Schedule,
}

pub(crate) struct Taken {
    pub lease: Lease,
    pub slot: Slot,
    pub harness: HarnessId,
}

pub(crate) struct Fleet {
    clock: Arc<dyn Clock>,
    room: Mutex<Room>,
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
        for (p, delegators) in &room.delegators {
            occupancy.keep_for(delegators, |a| {
                room.slots.values().any(|h| h.project == *p && h.agent == a)
            });
        }
        let (r, taken) = decide(&occupancy);
        if let Some(Taken {
            lease,
            slot,
            harness,
        }) = taken
        {
            room.retries.started(harness, lease, now);
            room.slots.insert(
                lease,
                Held {
                    slot,
                    project,
                    agent,
                },
            );
        }
        r
    }

    pub fn delegators(&self, project: ProjectId, delegators: Delegators) {
        let old = self
            .room
            .lock()
            .expect("fleet lock")
            .delegators
            .insert(project, delegators.clone());
        if old.is_some_and(|old| old != delegators) {
            self.changed();
        }
    }

    pub fn forget(&self, project: ProjectId) {
        let had = self
            .room
            .lock()
            .expect("fleet lock")
            .delegators
            .remove(&project)
            .is_some();
        if had {
            self.changed();
        }
    }

    pub(crate) fn try_ended(&self, lease: Lease) {
        let now = self.clock.now();
        self.room
            .lock()
            .expect("fleet lock")
            .retries
            .ended(lease, now);
    }

    pub fn hand_over(&self, from: Lease, to: Lease) -> bool {
        let mut room = self.room.lock().expect("fleet lock");
        match room.slots.remove(&from) {
            Some(held) => {
                room.slots.insert(to, held);
                true
            }
            None => false,
        }
    }

    pub fn release(&self, lease: Lease) {
        let now = self.clock.now();
        let freed = {
            let mut room = self.room.lock().expect("fleet lock");
            room.retries.ended(lease, now);
            room.slots.remove(&lease).is_some()
        };
        if freed {
            self.changed();
        }
    }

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
    use x100_core::id::RunId;

    fn login() -> Login {
        Login("/home/builder/.claude".into())
    }

    fn on_login() -> Slot {
        Slot {
            machine: MachineId::from_u128(1),
            login: Some(login()),
        }
    }

    fn taken(lease: Lease) -> Taken {
        Taken {
            lease,
            slot: on_login(),
            harness: HarnessId::from_u128(1),
        }
    }

    fn kept(fleet: &Fleet) -> u32 {
        fleet.allocate(ProjectId::from_u128(9), AgentId::from_u128(9), |o| {
            (o.kept_on(&login()), None)
        })
    }

    #[test]
    fn a_login_keeps_a_slot_for_each_manager_until_its_connection_holds_room() {
        let fleet = Fleet::new(Arc::new(x100_core::time::FakeClock::new(
            x100_core::time::Timestamp::from_millis(0),
        )));
        let (ours, theirs) = (ProjectId::from_u128(1), ProjectId::from_u128(2));
        let (lead, delegator, worker) = (
            AgentId::from_u128(1),
            AgentId::from_u128(2),
            AgentId::from_u128(3),
        );
        fleet.delegators(
            ours,
            Delegators {
                agents: BTreeSet::from([lead, delegator]),
                logins: BTreeSet::from([login()]),
            },
        );
        assert_eq!(kept(&fleet), 2);
        let theirs_lease = Lease::first(RunId::from_u128(10));
        fleet.allocate(theirs, delegator, |_| ((), Some(taken(theirs_lease))));
        let ours_worker = Lease::first(RunId::from_u128(11));
        fleet.allocate(ours, worker, |_| ((), Some(taken(ours_worker))));
        assert_eq!(kept(&fleet), 2);
        let ours_delegator = Lease::first(RunId::from_u128(12));
        fleet.allocate(ours, delegator, |_| ((), Some(taken(ours_delegator))));
        assert_eq!(kept(&fleet), 1);
        fleet.release(ours_delegator);
        assert_eq!(kept(&fleet), 2);
        fleet.forget(ours);
        assert_eq!(kept(&fleet), 0);
    }
}
