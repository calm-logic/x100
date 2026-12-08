use std::collections::BTreeSet;

use stateright::{Model, Property};

use super::{is_terminal, prove, refute};
use crate::Rejected;
use crate::event::Seq;
use crate::id::{InboxItemId, RunId};
use crate::inbox::{Inbox, InboxError};
use crate::run::{
    self, FAILURES_BEFORE_HOLDING, Failure, Lease, LeaseEvent, LeaseState, Receipts, Via,
};

type LeaseNext = fn(&LeaseState, &LeaseEvent) -> Result<LeaseState, Rejected>;
type Received = fn(Receipts, &LeaseEvent) -> Option<Receipts>;
type AtRestart = fn(&LeaseState, Receipts) -> Option<LeaseEvent>;
type Counts = fn(&Failure) -> bool;
type InboxApply = fn(&mut Inbox, Lease, &LeaseEvent) -> Result<Vec<InboxItemId>, InboxError>;

#[derive(Clone, Copy)]
struct Machines {
    lease: LeaseNext,
    received: Received,
    at_restart: AtRestart,
    counts: Counts,
    inbox: InboxApply,
}

const REAL: Machines = Machines {
    lease: run::next,
    received: run::received,
    at_restart: run::at_restart,
    counts: run::counts_toward_holding,
    inbox: Inbox::apply,
};

const RUN: RunId = RunId::from_u128(1);
const TASK_ITEM: InboxItemId = InboxItemId::from_u128(1);
const STEER: InboxItemId = InboxItemId::from_u128(2);
const START_FAILURE: Failure = Failure::ProcessExited { code: Some(1) };

struct Dispatch {
    m: Machines,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Leased {
    state: LeaseState,
    receipts: Receipts,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct State {
    leases: Vec<Leased>,
    inbox: Inbox,
    up: bool,
    runner: Option<u32>,
    process: Option<u32>,
    crashed: bool,
    pending_at_crash: bool,
    launches_after_crash: u8,
    unaccepted_at_restart: Vec<u32>,
    counted_at_restart: bool,
    start_failures: u8,
    failed_in_a_row: u8,
    counted: u32,
    held: bool,
    steer_sent: bool,
    steer_read: bool,
    steer_in_input: bool,
    handled: BTreeSet<InboxItemId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Grant,
    Launch,
    Launched,
    StartTurn,
    Accept,
    FailStart,
    SteerArrives,
    GiveSteer,
    ReadSteer,
    EndTurn,
    Crash,
    Restart,
    Retry,
}

fn lease(generation: u32) -> Lease {
    Lease {
        run: RUN,
        generation,
    }
}

impl State {
    fn live(&self) -> Option<u32> {
        let last = self.leases.last()?;
        last.state.is_live().then_some(self.leases.len() as u32)
    }

    fn of(&self, generation: u32) -> &Leased {
        &self.leases[generation as usize - 1]
    }

    fn running(&self) -> Option<u32> {
        self.live()
            .filter(|g| self.runner == Some(*g) && self.of(*g).state == LeaseState::Running)
    }
}

impl Dispatch {
    fn apply(&self, s: &mut State, generation: u32, event: &LeaseEvent) -> Option<()> {
        let l = s.of(generation).clone();
        let state = (self.m.lease)(&l.state, event).ok()?;
        let receipts = (self.m.received)(l.receipts, event)?;
        let handled = (self.m.inbox)(&mut s.inbox, lease(generation), event).ok()?;
        s.handled.extend(handled);
        s.leases[generation as usize - 1] = Leased { state, receipts };
        Some(())
    }
}

impl Model for Dispatch {
    type State = State;
    type Action = Step;

    fn init_states(&self) -> Vec<State> {
        let mut inbox = Inbox::default();
        inbox
            .deliver(TASK_ITEM, Seq(1))
            .expect("the task reaches an empty inbox");
        vec![State {
            leases: Vec::new(),
            inbox,
            up: true,
            runner: None,
            process: None,
            crashed: false,
            pending_at_crash: false,
            launches_after_crash: 0,
            unaccepted_at_restart: Vec::new(),
            counted_at_restart: false,
            start_failures: 0,
            failed_in_a_row: 0,
            counted: 0,
            held: false,
            steer_sent: false,
            steer_read: false,
            steer_in_input: false,
            handled: BTreeSet::new(),
        }]
    }

    fn actions(&self, _: &State, actions: &mut Vec<Step>) {
        actions.extend([
            Step::Grant,
            Step::Launch,
            Step::Launched,
            Step::StartTurn,
            Step::Accept,
            Step::FailStart,
            Step::SteerArrives,
            Step::GiveSteer,
            Step::ReadSteer,
            Step::EndTurn,
            Step::Crash,
            Step::Restart,
            Step::Retry,
        ]);
    }

    fn next_state(&self, s: &State, step: Step) -> Option<State> {
        let mut s = s.clone();
        match step {
            Step::Grant if s.up && !s.held && s.live().is_none() => {
                s.inbox.waiting().next()?;
                s.leases.push(Leased {
                    state: LeaseState::INITIAL,
                    receipts: Receipts::default(),
                });
                s.runner = Some(s.leases.len() as u32);
            }
            Step::Launch if s.up && s.process.is_none() => {
                let g = s.live().filter(|g| s.runner == Some(*g))?;
                if s.of(g).receipts.launched {
                    return None;
                }
                s.launches_after_crash += u8::from(s.crashed);
                s.process = Some(g);
            }
            Step::Launched if s.up => {
                let g = s.process.filter(|g| s.runner == Some(*g))?;
                self.apply(&mut s, g, &LeaseEvent::Launched { session: None })?;
            }
            Step::StartTurn if s.up => {
                let g = s.live().filter(|g| s.runner == Some(*g))?;
                let items: Vec<_> = s.inbox.waiting().collect();
                if items.is_empty() || !s.of(g).receipts.launched {
                    return None;
                }
                s.steer_in_input |= items.contains(&STEER);
                self.apply(&mut s, g, &LeaseEvent::TurnStarted { given: items })?;
            }
            Step::Accept => {
                let g = s.running()?;
                self.apply(&mut s, g, &LeaseEvent::PromptAccepted)?;
            }
            Step::FailStart if s.up && !s.crashed && s.start_failures < 3 => {
                let g = s.live().filter(|g| s.runner == Some(*g))?;
                if s.of(g).receipts.accepted {
                    return None;
                }
                self.apply(&mut s, g, &LeaseEvent::Failed(START_FAILURE))?;
                s.runner = None;
                s.process = None;
                s.start_failures += 1;
                s.failed_in_a_row += 1;
                s.counted += u32::from((self.m.counts)(&START_FAILURE));
                s.held = s.counted >= FAILURES_BEFORE_HOLDING;
            }
            Step::SteerArrives if !s.steer_sent => {
                s.steer_sent = true;
                s.inbox.deliver(STEER, Seq(2)).ok()?;
            }
            Step::GiveSteer => {
                let g = s.running()?;
                if !s.inbox.waiting().any(|i| i == STEER) {
                    return None;
                }
                let given = vec![STEER];
                let via = Via::Steer;
                self.apply(&mut s, g, &LeaseEvent::ItemsGiven { given, via })?;
            }
            Step::ReadSteer => {
                let g = s.running()?;
                let items: Vec<_> = s.inbox.unread_steers(lease(g)).collect();
                if items.is_empty() {
                    return None;
                }
                self.apply(&mut s, g, &LeaseEvent::SteerRead { items })?;
                s.steer_read = true;
            }
            Step::EndTurn => {
                let g = s.running()?;
                if !s.of(g).receipts.accepted {
                    return None;
                }
                self.apply(&mut s, g, &LeaseEvent::TurnEnded)?;
            }
            Step::Crash if s.up && !s.crashed => {
                s.up = false;
                s.crashed = true;
                s.runner = None;
                s.pending_at_crash = s.live().is_some_and(|g| !s.of(g).receipts.launched);
            }
            Step::Restart if !s.up => {
                s.process = None;
                if let Some(g) = s.live() {
                    let l = s.of(g).clone();
                    if let Some(event) = (self.m.at_restart)(&l.state, l.receipts) {
                        self.apply(&mut s, g, &event)?;
                        if let LeaseEvent::Failed(f) = &event {
                            s.counted_at_restart |= (self.m.counts)(f);
                        }
                    }
                    if !l.receipts.accepted {
                        s.unaccepted_at_restart.push(g);
                    }
                }
                s.up = true;
            }
            Step::Retry if s.held => {
                s.held = false;
                s.counted = 0;
                s.failed_in_a_row = 0;
            }
            _ => return None,
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(
                "an intent pending at a crash is carried out exactly once after the restart",
                |m, s: &State| {
                    s.launches_after_crash <= 1
                        && (!is_terminal(m, s)
                            || !s.pending_at_crash
                            || s.launches_after_crash == 1)
                },
            ),
            Property::always(
                "an unaccepted start is rewound at a restart and not counted",
                |_, s: &State| {
                    !s.counted_at_restart
                        && s.unaccepted_at_restart
                            .iter()
                            .all(|g| s.of(*g).state == LeaseState::Ended(run::EndReason::Rewound))
                },
            ),
            Property::always(
                "three start failures while the daemon runs hold the agent",
                |_, s: &State| u32::from(s.failed_in_a_row) < FAILURES_BEFORE_HOLDING || s.held,
            ),
            Property::always(
                "an unread steer is never handled until it is read or given again",
                |_, s: &State| !s.handled.contains(&STEER) || s.steer_read || s.steer_in_input,
            ),
            Property::always("every inbox item is handled in the end", |m, s: &State| {
                !is_terminal(m, s) || s.inbox.is_empty()
            }),
            Property::sometimes("an unread steer reaches the next turn", |_, s: &State| {
                s.handled.contains(&STEER) && !s.steer_read
            }),
            Property::sometimes("a start pending at a crash is rewound", |_, s: &State| {
                s.pending_at_crash && s.handled.contains(&TASK_ITEM)
            }),
            Property::sometimes(
                "an accepted lease is taken over after a crash",
                |_, s: &State| {
                    s.crashed
                        && s.leases.iter().any(|l| {
                            l.state == LeaseState::Failed(Failure::DaemonRestarted)
                                || l.state
                                    == LeaseState::Ended(run::EndReason::Stopped(
                                        run::StopReason::DaemonRestarted,
                                    ))
                        })
                        && s.handled.contains(&TASK_ITEM)
                },
            ),
        ]
    }
}

fn reconciles_only_launched(state: &LeaseState, r: Receipts) -> Option<LeaseEvent> {
    r.launched.then(|| run::at_restart(state, r)).flatten()
}

fn fails_unaccepted(state: &LeaseState, r: Receipts) -> Option<LeaseEvent> {
    match run::at_restart(state, r) {
        Some(LeaseEvent::Rewound) => Some(LeaseEvent::Failed(Failure::DaemonRestarted)),
        other => other,
    }
}

fn counts_unaccepted(state: &LeaseState, r: Receipts) -> Option<LeaseEvent> {
    match run::at_restart(state, r) {
        Some(LeaseEvent::Rewound) => Some(LeaseEvent::Failed(START_FAILURE)),
        other => other,
    }
}

fn counts_nothing(_: &Failure) -> bool {
    false
}

fn handles_unread_steers(
    inbox: &mut Inbox,
    lease: Lease,
    event: &LeaseEvent,
) -> Result<Vec<InboxItemId>, InboxError> {
    if *event == LeaseEvent::TurnEnded {
        let unread: Vec<_> = inbox.unread_steers(lease).collect();
        if !unread.is_empty() {
            inbox.steer_read(&unread, lease)?;
        }
    }
    inbox.apply(lease, event)
}

fn seeded(name: &str, m: Machines, property: &'static str) {
    refute(
        &format!("dispatch with bug {name}"),
        Dispatch { m },
        property,
    );
}

#[test]
fn a_dispatch_is_carried_out_once_across_a_crash() {
    prove("dispatch", Dispatch { m: REAL });
}

#[test]
fn a_restart_that_leaves_an_unlaunched_intent_live_is_caught() {
    seeded(
        "reconciles_only_launched",
        Machines {
            at_restart: reconciles_only_launched,
            ..REAL
        },
        "an intent pending at a crash is carried out exactly once after the restart",
    );
}

#[test]
fn a_restart_that_fails_an_unaccepted_start_is_caught() {
    seeded(
        "fails_unaccepted",
        Machines {
            at_restart: fails_unaccepted,
            ..REAL
        },
        "an unaccepted start is rewound at a restart and not counted",
    );
    seeded(
        "counts_unaccepted",
        Machines {
            at_restart: counts_unaccepted,
            ..REAL
        },
        "an unaccepted start is rewound at a restart and not counted",
    );
}

#[test]
fn start_failures_that_never_count_are_caught() {
    seeded(
        "counts_nothing",
        Machines {
            counts: counts_nothing,
            ..REAL
        },
        "three start failures while the daemon runs hold the agent",
    );
}

#[test]
fn a_turn_end_that_handles_an_unread_steer_is_caught() {
    seeded(
        "handles_unread_steers",
        Machines {
            inbox: handles_unread_steers,
            ..REAL
        },
        "an unread steer is never handled until it is read or given again",
    );
}
