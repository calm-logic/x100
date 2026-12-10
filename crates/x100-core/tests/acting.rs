use x100_core::agent::Agent;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::Corrupt;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, LeaseEvent, LeaseStart, Run, RunEvent, RunPurpose};
use x100_core::testing::{LogBuilder, fernleaf, opus};

fn swarm() -> (LogBuilder, AgentId, TaskId, TaskId) {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let worker = b.id(AgentId::new);
    b.push(
        Actor::Agent(f.lead),
        ProjectEvent::AgentAdded(Agent {
            id: worker,
            name: "Optimizer".into(),
        }),
    );
    let from = Party::Agent(f.lead);
    let a = b.open_delegated(from, worker, "Strategy A", "Index scan.", Effort::Medium);
    let c = b.open_delegated(from, worker, "Strategy C", "Bloom filter.", Effort::Medium);
    (b, worker, a, c)
}

fn started(b: &mut LogBuilder, agent: AgentId, task: TaskId) -> Lease {
    let grant = x100_core::testing::grant(opus(), Effort::Medium, LeaseStart::NewTask { task });
    b.grant_on(agent, Some(task), RunPurpose::Work, grant)
}

#[test]
fn a_connection_started_for_a_task_acts_for_that_task_only() {
    let (mut b, worker, a, c) = swarm();
    let on_a = started(&mut b, worker, a);
    b.push(
        Actor::Daemon,
        ProjectEvent::Lease {
            lease: on_a,
            event: LeaseEvent::TurnStarted { given: vec![] },
        },
    );
    let s = b.state();
    assert_eq!(
        s.lease(on_a).unwrap().task,
        Some(a),
        "it is on its own task"
    );
    assert_eq!(s.acting_lease_for(worker, Some(c)), None);
    assert_eq!(s.acting_lease_for(worker, Some(a)), Some(on_a));
    b.push(
        Actor::Daemon,
        ProjectEvent::Lease {
            lease: on_a,
            event: LeaseEvent::Stopped(x100_core::run::StopReason::DaemonRestarted),
        },
    );
    let on_c = started(&mut b, worker, c);
    assert_ne!(on_c.run, on_a.run, "each task has a run of its own");
    assert_eq!(b.state().acting_lease_for(worker, Some(c)), Some(on_c));
}

#[test]
fn a_second_run_or_live_lease_for_the_same_task_is_refused() {
    let (mut b, worker, a, _) = swarm();
    let first = started(&mut b, worker, a);
    let mut state = b.state().clone();
    let last = b.finish();
    let at = last.last().unwrap().at;
    let seq = Seq(last.len() as u64 + 1);
    let again = Envelope {
        seq,
        at,
        by: Actor::Daemon,
        event: ProjectEvent::RunOpened(Run {
            continues: None,
            id: RunId::from_u128(77),
            agent: worker,
            purpose: RunPurpose::Work,
            task: Some(a),
            parent: None,
        }),
    };
    let err = state.clone().apply(&again).unwrap_err();
    assert_eq!(*err.cause, Corrupt::SecondOpenRun(first.run));
    let grant = x100_core::testing::grant(opus(), Effort::Medium, LeaseStart::Wake);
    let second = Envelope {
        seq,
        at,
        by: Actor::Daemon,
        event: ProjectEvent::Run {
            run: first.run,
            event: RunEvent::LeaseGranted {
                generation: 2,
                grant: grant.clone(),
            },
        },
    };
    let err = state.clone().apply(&second).unwrap_err();
    assert_eq!(*err.cause, Corrupt::SecondLiveLease(first));
    let skipped = Envelope {
        event: ProjectEvent::Run {
            run: first.run,
            event: RunEvent::LeaseGranted {
                generation: 3,
                grant,
            },
        },
        ..second
    };
    let err = state.apply(&skipped).unwrap_err();
    assert_eq!(*err.cause, Corrupt::GenerationOutOfOrder { expected: 2 });
}

#[test]
fn a_closed_run_starts_no_turn_and_a_finished_task_opens_no_run() {
    let (mut b, worker, a, c) = swarm();
    let on_a = started(&mut b, worker, a);
    b.push(
        Actor::Agent(worker),
        ProjectEvent::Task {
            task: a,
            event: x100_core::task::TaskEvent::Cancelled {
                reason: "Strategy C won.".into(),
            },
        },
    );
    let state = b.state().clone();
    assert!(!state.run(on_a.run).unwrap().is_open(), "A's run closed");
    let last = b.finish();
    let next = |event| Envelope {
        seq: Seq(last.len() as u64 + 1),
        at: last.last().unwrap().at,
        by: Actor::Daemon,
        event,
    };
    let turn = next(ProjectEvent::Lease {
        lease: on_a,
        event: LeaseEvent::TurnStarted { given: vec![] },
    });
    let err = state.clone().apply(&turn).unwrap_err();
    assert_eq!(*err.cause, Corrupt::RunClosed(on_a.run));
    let ended = next(ProjectEvent::Lease {
        lease: on_a,
        event: LeaseEvent::Stopped(x100_core::run::StopReason::DaemonRestarted),
    });
    state
        .clone()
        .apply(&ended)
        .expect("a closed run's live lease still ends");
    let opened = |task, id| {
        next(ProjectEvent::RunOpened(Run {
            continues: None,
            id: RunId::from_u128(id),
            agent: worker,
            purpose: RunPurpose::Work,
            task: Some(task),
            parent: None,
        }))
    };
    let err = state.clone().apply(&opened(a, 78)).unwrap_err();
    assert_eq!(*err.cause, Corrupt::RunOver(RunId::from_u128(78)));
    state
        .clone()
        .apply(&opened(c, 79))
        .expect("a task the agent holds opens its run");
}

#[test]
fn a_review_run_opens_only_for_an_agent_outside_the_tasks_chain_and_a_work_run_by_it_does_not() {
    let f = fernleaf();
    let state = x100_core::fold::ProjectState::fold(&f.log).expect("fernleaf folds");
    let (task, assignee, delegator) = state
        .tasks()
        .find_map(|t| match &t.state {
            x100_core::task::TaskState::InReview(a, _, x100_core::task::ReviewState::Requested) => {
                match a.delegator {
                    Party::Agent(d) if d != a.assignee => Some((t.task.id, a.assignee, d)),
                    _ => None,
                }
            }
            _ => None,
        })
        .expect("a task in review by an agent");
    let reviewer = state
        .agents()
        .find(|a| {
            state
                .review_run_of(a.id)
                .is_some_and(|r| r.run.task == Some(task))
        })
        .expect("the review run x100 opened for it")
        .id;
    let outsider = state
        .agents()
        .find(|a| {
            ![assignee, delegator, reviewer].contains(&a.id)
                && state.open_run(a.id, Some(task)).is_none()
                && a.state != x100_core::agent::AgentState::Retired
        })
        .expect("an agent outside the task's chain")
        .id;
    let last = f.log.last().unwrap();
    let opened = |agent, purpose, id| Envelope {
        seq: Seq(last.seq.0 + 1),
        at: last.at,
        by: Actor::Daemon,
        event: ProjectEvent::RunOpened(Run {
            continues: None,
            id: RunId::from_u128(id),
            agent,
            purpose,
            task: Some(task),
            parent: None,
        }),
    };
    let err = state
        .clone()
        .apply(&opened(delegator, RunPurpose::Review, 81))
        .unwrap_err();
    assert_eq!(*err.cause, Corrupt::NotAReviewer(RunId::from_u128(81)));
    let author = state
        .open_run(assignee, Some(task))
        .expect("the author's run continues");
    let err = state
        .clone()
        .apply(&opened(assignee, RunPurpose::Review, 82))
        .unwrap_err();
    assert_eq!(*err.cause, Corrupt::SecondOpenRun(author.run.id));
    state
        .clone()
        .apply(&opened(outsider, RunPurpose::Review, 83))
        .expect("an agent outside the task's chain opens a review run on it");
    let err = state
        .clone()
        .apply(&opened(outsider, RunPurpose::Work, 84))
        .unwrap_err();
    assert_eq!(*err.cause, Corrupt::RunOver(RunId::from_u128(84)));
}
