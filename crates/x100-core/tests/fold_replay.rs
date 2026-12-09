use proptest::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use x100_core::agent::AgentEvent;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, DaemonState, FoldError, ProjectState, Record};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, RunId};
use x100_core::machine::{MachineKind, Rejected};
use x100_core::party::Actor;
use x100_core::run::{
    Fenced, Lease, LeaseEvent, LeaseGrant, LeaseStart, Run, RunEvent, RunPurpose,
};
use x100_core::skill::{SkillScope, SkillVersion};
use x100_core::task::{Outcome, Report, TaskEvent};
use x100_core::testing::{Fernleaf, daemon_log, fernleaf, opus};
use x100_core::time::Timestamp;

trait Fold: Default + Clone + PartialEq + std::fmt::Debug + Serialize + DeserializeOwned {
    type Event: Clone;
    fn apply(&mut self, e: &Envelope<Self::Event>) -> Result<(), FoldError>;
}

impl Fold for ProjectState {
    type Event = ProjectEvent;
    fn apply(&mut self, e: &Envelope<ProjectEvent>) -> Result<(), FoldError> {
        ProjectState::apply(self, e).map(|_| ())
    }
}

impl Fold for DaemonState {
    type Event = DaemonEvent;
    fn apply(&mut self, e: &Envelope<DaemonEvent>) -> Result<(), FoldError> {
        DaemonState::apply(self, e).map(|_| ())
    }
}

fn fold<S: Fold>(state: &mut S, events: &[Envelope<S::Event>]) {
    for e in events {
        state.apply(e).unwrap();
    }
}

fn through_json<S: Fold>(state: &S) -> S {
    serde_json::from_str(&serde_json::to_string(state).unwrap()).unwrap()
}

fn with_snapshots<S: Fold>(log: &[Envelope<S::Event>], splits: &[usize]) -> S {
    let mut state = S::default();
    let mut at = 0;
    for &split in splits {
        fold(&mut state, &log[at..split]);
        state = through_json(&state);
        at = split;
    }
    fold(&mut state, &log[at..]);
    state
}

fn every_split_gives_the_whole_logs_state<S: Fold>(log: &[Envelope<S::Event>]) {
    let mut whole = S::default();
    fold(&mut whole, log);
    let mut prefix = S::default();
    for split in 0..=log.len() {
        let mut resumed = through_json(&prefix);
        fold(&mut resumed, &log[split..]);
        assert_eq!(resumed, whole, "a snapshot after {split} events");
        if split < log.len() {
            prefix.apply(&log[split]).unwrap();
        }
    }
}

#[test]
fn a_project_snapshot_at_any_point_plus_the_rest_gives_the_whole_logs_state() {
    every_split_gives_the_whole_logs_state::<ProjectState>(&fernleaf().log);
}

#[test]
fn a_daemon_snapshot_at_any_point_plus_the_rest_gives_the_whole_logs_state() {
    every_split_gives_the_whole_logs_state::<DaemonState>(&daemon_log(Timestamp::from_millis(0)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn any_number_of_snapshots_gives_the_same_state(
        splits in prop::collection::btree_set(0usize..=680, 0..6)
    ) {
        let log = fernleaf().log;
        let splits: Vec<_> = splits.into_iter().filter(|s| *s <= log.len()).collect();
        let whole = ProjectState::fold(&log).unwrap();
        prop_assert_eq!(with_snapshots::<ProjectState>(&log, &splits), whole);
    }

    #[test]
    fn folding_is_deterministic(len in 0usize..=680) {
        let log = fernleaf().log;
        let prefix = &log[..len.min(log.len())];
        let a = ProjectState::fold(prefix).unwrap();
        let b = ProjectState::fold(prefix).unwrap();
        prop_assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
        prop_assert_eq!(a, b);
    }
}

#[test]
fn the_scenario_is_the_same_log_every_time() {
    assert_eq!(fernleaf().log, fernleaf().log);
}

fn appended(
    f: &Fernleaf,
    by: Actor,
    event: ProjectEvent,
) -> (ProjectState, Envelope<ProjectEvent>) {
    let state = ProjectState::fold(&f.log).unwrap();
    let last = f.log.last().unwrap();
    let e = Envelope {
        seq: Seq(last.seq.0 + 1),
        at: last.at,
        by,
        event,
    };
    (state, e)
}

#[test]
fn an_event_a_machine_rejects_is_an_error_naming_the_record() {
    let f = fernleaf();
    let report = TaskEvent::Reported(Report {
        outcome: Outcome::Completed,
        summary: "again".into(),
        shown: x100_core::evidence::Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    });
    let event = ProjectEvent::Task {
        task: f.smoke,
        event: report,
    };
    let (mut state, e) = appended(&f, Actor::Agent(f.tech), event);
    let err = state.apply(&e).unwrap_err();
    assert_eq!(
        err,
        FoldError {
            seq: e.seq,
            record: Some(Record::Task(f.smoke)),
            cause: Box::new(Corrupt::Rejected(Rejected {
                machine: MachineKind::Task,
                state: "Done",
                event: "Reported",
            })),
        }
    );
    assert!(err.to_string().contains(&f.smoke.to_string()));
}

#[test]
fn a_rejected_event_in_the_middle_of_a_log_stops_the_fold_there() {
    let f = fernleaf();
    let mut log = f.log.clone();
    let i = log
        .iter()
        .position(|e| matches!(e.event, ProjectEvent::Lease { .. }))
        .unwrap();
    let ProjectEvent::Lease { lease, .. } = log[i].event else {
        unreachable!()
    };
    log[i].event = ProjectEvent::Lease {
        lease,
        event: LeaseEvent::Compacted,
    };
    let err = ProjectState::fold(&log).unwrap_err();
    assert_eq!(err.seq, log[i].seq);
    assert_eq!(err.record, Some(Record::Lease(lease)));
    assert!(matches!(*err.cause, Corrupt::Rejected(r) if r.machine == MachineKind::Lease));
}

#[test]
fn events_out_of_order_or_before_the_project_exists_are_errors() {
    let f = fernleaf();
    let mut state = ProjectState::default();
    let err = state.apply(&f.log[1]).unwrap_err();
    assert_eq!(*err.cause, Corrupt::OutOfOrder { expected: Seq(1) });

    let mut second_first = f.log[1].clone();
    second_first.seq = Seq(1);
    let err = ProjectState::default().apply(&second_first).unwrap_err();
    assert_eq!(*err.cause, Corrupt::NotCreated);

    state.apply(&f.log[0]).unwrap();
    let mut again = f.log[0].clone();
    again.seq = Seq(2);
    assert_eq!(
        *state.apply(&again).unwrap_err().cause,
        Corrupt::AlreadyCreated
    );
}

fn granted_on(
    f: &Fernleaf,
    agent: x100_core::id::AgentId,
    task: Option<x100_core::id::TaskId>,
    grant: LeaseGrant,
) -> (ProjectState, Envelope<ProjectEvent>) {
    let held = ProjectState::fold(&f.log)
        .expect("fernleaf folds")
        .open_run(agent, task)
        .map(|r| (r.run.id, r.generations + 1));
    let (run, generation) = held.unwrap_or((RunId::from_u128(999), 1));
    let opened = ProjectEvent::RunOpened(Run {
        continues: None,
        id: run,
        agent,
        purpose: RunPurpose::Work,
        task,
        parent: None,
    });
    let granted = ProjectEvent::Run {
        run,
        event: RunEvent::LeaseGranted { generation, grant },
    };
    if held.is_some() {
        return appended(f, Actor::Daemon, granted);
    }
    let (mut state, e) = appended(f, Actor::Daemon, opened);
    state.apply(&e).expect("the run opens");
    let granted = Envelope {
        seq: Seq(e.seq.0 + 1),
        event: granted,
        ..e
    };
    (state, granted)
}

#[test]
fn a_second_live_lease_for_an_agent_is_an_error() {
    let f = fernleaf();
    let grant = x100_core::testing::grant(opus(), Effort::High, LeaseStart::Wake);
    let (mut state, e) = granted_on(&f, f.backend, None, grant);
    let err = state.apply(&e).unwrap_err();
    assert_eq!(*err.cause, Corrupt::AgentFull(f.backend_lease));
}

#[test]
fn a_lease_outside_the_projects_effort_range_is_an_error() {
    let f = fernleaf();
    let range = EffortRange::new(Effort::Low, Effort::High).unwrap();
    let (mut state, e) = appended(
        &f,
        Actor::Builder,
        ProjectEvent::SettingChanged(x100_core::project::SettingChange::Effort(range)),
    );
    state.apply(&e).expect("the builder sets the range");
    let run = RunId::from_u128(999);
    let opened = Envelope {
        seq: Seq(e.seq.0 + 1),
        by: Actor::Daemon,
        event: ProjectEvent::RunOpened(Run {
            continues: None,
            id: run,
            agent: f.research,
            purpose: RunPurpose::Work,
            task: None,
            parent: None,
        }),
        ..e
    };
    state.apply(&opened).expect("the run opens");
    let grant = x100_core::testing::grant(opus(), Effort::Max, LeaseStart::Wake);
    let granted = Envelope {
        seq: Seq(opened.seq.0 + 1),
        event: ProjectEvent::Run {
            run,
            event: RunEvent::LeaseGranted {
                generation: 1,
                grant,
            },
        },
        ..opened
    };
    let err = state.apply(&granted).unwrap_err();
    assert_eq!(
        *err.cause,
        Corrupt::OutOfRange {
            effort: Effort::Max,
            range,
        }
    );
}

#[test]
fn a_stale_lease_generations_events_are_refused() {
    let f = fernleaf();
    let live = f.backend_lease;
    assert!(live.generation >= 2, "fernleaf's backend was taken over");
    let stale = Lease {
        generation: live.generation - 1,
        ..live
    };
    let (mut state, e) = appended(
        &f,
        Actor::Daemon,
        ProjectEvent::Lease {
            lease: stale,
            event: LeaseEvent::TurnInterrupted,
        },
    );
    let err = state.clone().apply(&e).unwrap_err();
    assert_eq!(
        *err.cause,
        Corrupt::Fenced(Fenced::Stale {
            lease: stale,
            live: live.generation
        })
    );
    let control = Envelope {
        event: ProjectEvent::Lease {
            lease: live,
            event: LeaseEvent::ContextReported(x100_core::run::ContextFill {
                used: 1,
                window: 10,
            }),
        },
        ..e
    };
    state
        .apply(&control)
        .expect("the live generation is admitted");
}

#[test]
fn a_direct_skill_change_folds_and_updates_version() {
    let f = fernleaf();
    let direct = ProjectEvent::SkillCommitted {
        scope: SkillScope::Project,
        skill: x100_core::testing::deploy_skill(),
        version: SkillVersion(9),
        commit: CommitId("c".into()),
    };
    let (mut state, e) = appended(&f, Actor::Daemon, direct);
    state.apply(&e).expect("a direct commit is accepted");
    assert_eq!(state.skills().last().unwrap().version, SkillVersion(9));
}

#[test]
fn an_agent_that_takes_the_leads_name_is_an_error() {
    let f = fernleaf();
    for name in ["Lead", " lead "] {
        let event = ProjectEvent::AgentAdded(x100_core::agent::Agent {
            id: AgentId::from_u128(77),
            name: name.into(),
        });
        let (mut state, e) = appended(&f, Actor::Agent(f.lead), event);
        assert_eq!(
            *state.apply(&e).unwrap_err().cause,
            Corrupt::LeadsName(name.into())
        );
    }
    let event = ProjectEvent::AgentAdded(x100_core::agent::Agent {
        id: AgentId::from_u128(77),
        name: "Leader".into(),
    });
    let (mut state, e) = appended(&f, Actor::Agent(f.lead), event);
    state.apply(&e).expect("another name is free");
}

#[test]
fn a_daemon_event_on_a_record_it_does_not_know_is_an_error() {
    let mut log = daemon_log(Timestamp::from_millis(0));
    let next = Seq(log.len() as u64 + 1);
    log.push(Envelope {
        seq: next,
        at: Timestamp::from_millis(10_000_000),
        by: Actor::Daemon,
        event: DaemonEvent::CoolOffEnded(x100_core::testing::gpt()),
    });
    let err = DaemonState::fold(&log).unwrap_err();
    assert_eq!(err.seq, next);
    assert_eq!(err.record, Some(Record::Harness(x100_core::testing::CODEX)));
    assert_eq!(*err.cause, Corrupt::Unknown);
}

#[test]
fn an_agent_goes_back_to_waiting_only_with_a_wait_open() {
    use x100_core::agent::AgentState;
    use x100_core::id::InboxItemId;
    use x100_core::inbox::InboxItem;

    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let agent = state
        .agents()
        .find(|a| a.waits.is_empty() && a.state != AgentState::Retired)
        .map(|a| a.id)
        .expect("an agent with no wait open");
    let woken = ProjectEvent::Agent {
        agent,
        event: AgentEvent::Delivered {
            item: InboxItemId::from_u128(9999),
            what: InboxItem::Task { task: f.smoke },
        },
    };
    let (mut state, e) = appended(&f, Actor::Daemon, woken);
    state.apply(&e).unwrap();
    let back = Envelope {
        seq: Seq(e.seq.0 + 1),
        at: e.at,
        by: Actor::Daemon,
        event: ProjectEvent::Agent {
            agent,
            event: AgentEvent::StillWaiting,
        },
    };
    let err = state.apply(&back).unwrap_err();
    assert_eq!(err.record, Some(Record::Agent(agent)));
    assert_eq!(
        *err.cause,
        Corrupt::Rejected(Rejected {
            machine: MachineKind::Agent,
            state: "Working",
            event: "StillWaiting",
        })
    );
    assert_eq!(
        state.agent(agent).unwrap().state,
        AgentState::Working,
        "a refused event changes nothing"
    );
}
