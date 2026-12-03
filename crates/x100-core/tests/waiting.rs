//! What waits for the builder, derived by the fold: each kind appears from the events that make it
//! and leaves by its own rule; a pause holds the jobs that start turns and moves the deadlines it
//! lived through; a stop holds its agents until it is lifted.

use std::time::Duration;

use x100_core::action::{ActionKind, ClassifiedBy, Request};
use x100_core::agent::AgentEvent;
use x100_core::control::{Stop, StopTarget};
use x100_core::driver::Incompatible;
use x100_core::event::ProjectEvent;
use x100_core::fold::{Key, ProjectState, Stuck, WaitingKind};
use x100_core::id::DriverId;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::ledger::BudgetReached;
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure, TaskState, Verdict};
use x100_core::testing::{LogBuilder, fernleaf};

fn keys(s: &ProjectState) -> Vec<Key> {
    s.waiting().iter().map(|w| w.key()).collect()
}

fn has(s: &ProjectState, key: Key) -> bool {
    keys(s).contains(&key)
}

fn some_driver(s: &ProjectState) -> DriverId {
    s.drivers().next().expect("fernleaf has drivers").driver.id
}

#[test]
fn a_budget_and_a_question_wait_until_the_budget_is_raised_and_the_builder_answers() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let marketing = Key::Budget(BudgetReached::Lead(f.marketing));
    let question = Key::Question(f.budget_question);
    assert!(has(b.state(), marketing), "{:?}", keys(b.state()));
    assert!(has(b.state(), question), "{:?}", keys(b.state()));
    let budget = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == marketing);
    let Some(WaitingKind::Budget { spent, limit, .. }) = budget.map(|w| w.kind) else {
        panic!("the budget item says what was spent");
    };
    assert!(spent >= limit);

    // Clients send the chosen question as the reply-to when the builder answers it.
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(77),
            route: Route::BuilderToCeo,
            body: "Spend what it needs.".into(),
            attachments: vec![],
            in_reply_to: Some(f.budget_question),
            question: None,
        }),
    );
    assert!(!has(b.state(), question));
    assert!(
        has(b.state(), marketing),
        "a message does not raise a budget"
    );

    b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::Budget(Money::from_dollars(1000))),
    );
    b.push(
        Actor::Builder,
        ProjectEvent::Agent {
            agent: f.marketing,
            event: AgentEvent::BudgetSet(Money::from_dollars(80)),
        },
    );
    assert!(!has(b.state(), marketing), "{:?}", keys(b.state()));
}

/// The questions of the chief's the builder never saw (2026-11-29): one is listed only while the
/// chief waits on its reply, and a message of the builder's about anything answered them all. Now
/// each one waits, waited on or asked in words, until the builder answers it: a message sent in
/// reply answers its own. Clients select the chief's newest for an ordinary send, while a new
/// thread answers none. A message that asks nothing, or says it needs no reply, never waits.
#[test]
fn every_question_of_the_chiefs_waits_until_the_builder_answers_it() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let questions = |s: &ProjectState| -> Vec<x100_core::id::MessageId> {
        s.waiting()
            .iter()
            .filter_map(|w| match w.kind {
                WaitingKind::Question { message } => Some(message),
                _ => None,
            })
            .collect()
    };
    let open = |s: &ProjectState| -> Vec<x100_core::id::MessageId> {
        s.open_questions().map(|m| m.message.id).collect()
    };
    let say = |b: &mut LogBuilder,
               id: u128,
               route: Route,
               body: &str,
               reply: Option<x100_core::id::MessageId>| {
        let id = x100_core::id::MessageId::from_u128(id);
        let by = match route {
            Route::BuilderToCeo => Actor::Builder,
            _ => Actor::Agent(f.ceo),
        };
        b.push(
            by,
            ProjectEvent::MessageSent(Message {
                id,
                route,
                body: body.into(),
                attachments: vec![],
                in_reply_to: reply,
                question: None,
            }),
        );
        id
    };
    // Fernleaf's chief waits on its budget question; the next two it asks and does not wait on.
    let waited = f.budget_question;
    let revoke = say(
        &mut b,
        81,
        Route::CeoToBuilder,
        "Which revoke case comes first?",
        None,
    );
    say(&mut b, 82, Route::CeoToBuilder, "The header is in.", None);
    say(
        &mut b,
        83,
        Route::CeoToBuilder,
        "Shall I go on with the footer? No reply needed: I will unless you say.",
        None,
    );
    say(
        &mut b,
        84,
        Route::CeoToBuilder,
        "The layout is at https://x100.dev/page?id=3 now.",
        None,
    );
    let disk = say(
        &mut b,
        85,
        Route::CeoToBuilder,
        "Is the disk alert still on?",
        None,
    );
    assert_eq!(questions(b.state()), [waited, revoke, disk]);
    assert_eq!(open(b.state()), [waited, revoke, disk], "one rule for both");

    // An unrelated thread answers none. Clients supply a reply-to for an ordinary send.
    say(&mut b, 89, Route::BuilderToCeo, "A separate task.", None);
    assert_eq!(questions(b.state()), [waited, revoke, disk]);
    say(
        &mut b,
        90,
        Route::BuilderToCeo,
        "It is off now.",
        Some(disk),
    );
    assert_eq!(questions(b.state()), [waited, revoke]);
    say(
        &mut b,
        91,
        Route::BuilderToCeo,
        "Spend what it needs.",
        Some(waited),
    );
    assert_eq!(questions(b.state()), [revoke]);
    say(
        &mut b,
        92,
        Route::BuilderToCeo,
        "The admin's first.",
        Some(revoke),
    );
    assert!(questions(b.state()).is_empty());
}

#[test]
fn a_held_action_and_a_held_merge_wait_until_decided() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let driver = some_driver(b.state());
    let held = b.held(
        f.backend,
        Request::Command {
            driver,
            command: "rm -rf dist".into(),
        },
        ActionKind::DeleteData,
        ClassifiedBy::Rules,
        "deletes files",
    );
    let merge = b.held(
        f.tech,
        Request::Merge { task: f.api },
        ActionKind::Merge,
        ClassifiedBy::Rules,
        "puts work into main",
    );
    let list = b.state().waiting();
    let kinds: Vec<_> = list.iter().map(|w| &w.kind).collect();
    assert!(kinds.contains(&&WaitingKind::Held {
        action: held,
        agent: f.backend
    }));
    assert!(kinds.contains(&&WaitingKind::Merge {
        action: merge,
        task: f.api,
        agent: f.tech
    }));
    b.decide(held, x100_core::action::Decision::Denied);
    b.decide(merge, x100_core::action::Decision::Approved);
    assert!(!has(b.state(), Key::Action(held)));
    assert!(!has(b.state(), Key::Action(merge)));
}

#[test]
fn a_stuck_agent_waits_until_a_driver_is_found_or_its_report_is_reviewed() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    // Backend is working on the API. Nothing it may run on is allowed any more.
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::NoDriver(vec![Incompatible::NothingAllowed]),
        },
    );
    let since = b.now();
    let item = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == Key::NoDriver(f.backend))
        .expect("an agent no setting lets run is stuck");
    assert_eq!(item.since, since);
    // A refusal the daemon waits out by itself is queued work, not stuck.
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::NoDriver(vec![Incompatible::MemoryLow {
                free: x100_core::capacity::ByteCount(1),
                floor: x100_core::capacity::ByteCount(2),
            }]),
        },
    );
    assert!(!has(b.state(), Key::NoDriver(f.backend)));
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::DriverFound,
        },
    );

    // The daemon gives the API up for Backend: Tech, its delegator, has to review it.
    let report = Report {
        outcome: Outcome::Failed(TaskFailure::NoProgress { turns: 5 }),
        summary: "It took 5 turns in a row without reporting or waiting.".into(),
        shown: Default::default(),
        change: None,
        coverage: Vec::new(),
    };
    b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(report),
        },
    );
    let gave_up = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == Key::GaveUp(f.api))
        .expect("a task the daemon gave up is stuck");
    assert_eq!(
        gave_up.kind,
        WaitingKind::Stuck {
            agent: f.backend,
            why: Stuck::GaveUp {
                task: f.api,
                failure: TaskFailure::NoProgress { turns: 5 },
                builders: false,
            }
        }
    );
    b.push(
        Actor::Agent(f.tech),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reviewed(Verdict::SendBack {
                note: "Try again".into(),
                effort: None,
            }),
        },
    );
    assert!(!has(b.state(), Key::GaveUp(f.api)));
}

#[test]
fn stopped_work_and_a_paused_project_wait_until_started_again_and_resumed() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let target = StopTarget::Task(f.api);
    assert!(
        b.state().task_is_live(f.api),
        "Backend is at work on the API"
    );
    b.push(
        Actor::Builder,
        ProjectEvent::Stopped(Stop {
            target,
            agents: vec![f.backend],
            tasks: vec![f.api],
        }),
    );
    assert!(has(b.state(), Key::Stopped(target)));
    assert!(has(
        b.state(),
        Key::Budget(BudgetReached::Lead(f.marketing))
    ));
    // A client's snapshot carries both, and reads back the same.
    let json = serde_json::to_string(b.state()).expect("a snapshot serialises");
    let back: ProjectState = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, b.state());
    assert!(b.state().stop_holding(f.backend).is_some());
    assert!(b.state().stop_covering(f.api).is_some());
    assert!(
        !b.state().task_is_live(f.api),
        "stopped work shows no live dot"
    );
    assert!(b.state().stop_holding(f.tech).is_none());
    b.push(Actor::Builder, ProjectEvent::StartedAgain { target });
    assert!(!has(b.state(), Key::Stopped(target)));
    assert!(b.state().stop_holding(f.backend).is_none());

    assert!(b.state().task_is_live(f.api));
    b.push(Actor::Builder, ProjectEvent::Paused);
    assert!(has(b.state(), Key::Paused));
    let running = b
        .state()
        .drivers()
        .any(|d| d.state == x100_core::driver::DriverState::Running);
    assert_eq!(
        b.state().is_live(),
        running,
        "a paused project is live only while a turn runs"
    );
    b.push(Actor::Builder, ProjectEvent::Resumed);
    assert!(!has(b.state(), Key::Paused));
}

#[test]
fn the_fold_refuses_a_second_pause_a_resume_unpaused_and_lifting_what_is_not_stopped() {
    let f = fernleaf();
    let mut s = ProjectState::fold(&f.log).unwrap();
    let next = |s: &ProjectState, event| x100_core::event::Envelope {
        seq: x100_core::event::Seq(s.seq().unwrap().0 + 1),
        at: f.log.last().unwrap().at,
        by: Actor::Builder,
        event,
    };
    assert!(s.apply(&next(&s, ProjectEvent::Resumed)).is_err());
    s.apply(&next(&s, ProjectEvent::Paused)).unwrap();
    assert!(s.apply(&next(&s, ProjectEvent::Paused)).is_err());
    let lift = ProjectEvent::StartedAgain {
        target: StopTarget::Agent(f.backend),
    };
    assert!(s.apply(&next(&s, lift)).is_err());
}

/// Every job of the project with when it is due, if it is still to fire.
fn dues(s: &ProjectState) -> Vec<(x100_core::id::JobId, ProjectJob, x100_core::time::Timestamp)> {
    s.jobs()
        .filter_map(|j| match j.state {
            JobState::Scheduled { due, .. } => Some((j.job.id, j.job.does.clone(), due)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pause_holds_the_jobs_that_start_turns_and_moves_the_deadlines_it_lived_through() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let soon = b.now() + Duration::from_secs(600);
    let warm = b.schedule_routine(
        Schedule::Once { at: soon },
        ProjectRoutine::EndWarmPeriod {
            driver: some_driver(b.state()),
        },
    );
    let driver_wait = b.schedule_routine(
        Schedule::Once { at: soon },
        ProjectRoutine::DriverWaitDeadline { agent: f.backend },
    );
    let wake = x100_core::id::JobId::from_u128(91);
    b.push(
        Actor::Agent(f.ceo),
        ProjectEvent::JobScheduled(x100_core::job::Job {
            id: wake,
            when: Schedule::Once { at: soon },
            does: ProjectJob::Wake {
                scheduled_by: f.ceo,
                agent: f.ceo,
                note: "Check the launch".into(),
            },
        }),
    );
    let before = dues(b.state());
    let waits_before: Vec<_> = b
        .state()
        .agents()
        .flat_map(|a| a.waits.values().map(|w| (w.id, w.deadline)))
        .collect();
    assert!(!waits_before.is_empty(), "fernleaf has agents waiting");
    assert!(
        before
            .iter()
            .any(|(_, d, _)| matches!(d, ProjectJob::Wake { .. } | ProjectJob::Delegate { .. }))
    );

    b.push(Actor::Builder, ProjectEvent::Paused);
    let paused_at = b.now();
    let runnable: Vec<_> = b.state().runnable_jobs().collect();
    assert!(runnable.iter().any(|j| j.job.id == warm));
    assert!(
        runnable.iter().all(|j| matches!(
            j.job.does,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { .. })
        )),
        "only a warm period's end fires in a pause"
    );

    // A deadline that starts in the pause, as a round opened by a score would.
    b.advance(Duration::from_secs(3600));
    let late_at = b.now() + Duration::from_secs(600);
    let late = b.schedule_routine(
        Schedule::Once { at: late_at },
        ProjectRoutine::DriverWaitDeadline { agent: f.frontend },
    );
    let late_scheduled = b.now();
    b.advance(Duration::from_secs(4 * 3600));
    b.push(Actor::Builder, ProjectEvent::Resumed);
    let resumed_at = b.now();
    let paused_for = resumed_at.since(paused_at);

    let after = dues(b.state());
    for (id, does, due) in &before {
        let now_due = after.iter().find(|(j, ..)| j == id).map(|(.., d)| *d);
        let expected = match does {
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { .. })
            | ProjectJob::Wake { .. }
            | ProjectJob::Delegate { .. } => *due,
            ProjectJob::Routine(_) => *due + paused_for,
        };
        assert_eq!(now_due, Some(expected), "{does:?}");
    }
    assert!(before.iter().any(|(j, ..)| *j == driver_wait));
    let late_due = after.iter().find(|(j, ..)| *j == late).unwrap().2;
    assert_eq!(late_due, late_at + resumed_at.since(late_scheduled));
    for (wait, deadline) in waits_before {
        let now = b
            .state()
            .agents()
            .find_map(|a| a.waits.get(&wait))
            .map(|w| w.deadline);
        assert_eq!(
            now,
            Some(deadline + paused_for),
            "a wait's deadline moves with its job"
        );
    }
    assert_eq!(b.state().runnable_jobs().count(), b.state().jobs().count());
}

/// One reason of each kind the router gives.
fn every_reason() -> Vec<Incompatible> {
    use x100_core::capacity::{Account, ByteCount};
    use x100_core::harness::{HarnessModel, Login, ModelName};
    use x100_core::id::{HarnessId, MachineId};
    use x100_core::money::Percent;
    let harness = HarnessId::from_u128(1);
    vec![
        Incompatible::NoEffortInRange,
        Incompatible::NothingAllowed,
        Incompatible::HarnessBlocked(harness),
        Incompatible::CoolingOff(HarnessModel {
            harness,
            model: ModelName("m".into()),
        }),
        Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        },
        Incompatible::LoginFull {
            login: Login("/l".into()),
        },
        Incompatible::Budget(BudgetReached::Project),
        Incompatible::Allowance {
            account: Account::Harness(harness),
            window: "5-hour".into(),
            used: Percent::ALL,
            stops_at: Percent::new(90).unwrap(),
            resets_at: None,
        },
        Incompatible::MemoryLow {
            free: ByteCount(1),
            floor: ByteCount(2),
        },
        Incompatible::DiskLow {
            free: ByteCount(1),
            floor: ByteCount(2),
        },
        Incompatible::RoundOver(x100_core::objective::RoundNo(1)),
    ]
}

/// Whether a reason is one only a setting clears. Written out, not asked of the code under test.
fn only_a_setting(w: &Incompatible) -> bool {
    matches!(
        w,
        Incompatible::NoEffortInRange | Incompatible::NothingAllowed
    )
}

/// What an agent waits for, by its reasons. One row for each arm alone and for every pair of
/// arms in both orders, so the order of the arms is pinned: a budget holds every driver alike and
/// is its own item, so it comes before capacity; capacity clears by itself, so it comes before
/// the round's end; and a blocked harness comes before a setting.
#[test]
fn what_a_wait_for_a_driver_waits_for_is_decided_by_its_reasons_in_a_fixed_order() {
    use x100_core::capacity::ByteCount;
    use x100_core::driver::DriverWait::{self, *};
    use x100_core::harness::{HarnessModel, ModelName};
    use x100_core::id::HarnessId;
    use x100_core::objective::RoundNo;
    let harness = HarnessId::from_u128(1);
    let budget = Incompatible::Budget(BudgetReached::Project);
    let cooling = Incompatible::CoolingOff(HarnessModel {
        harness,
        model: ModelName("m".into()),
    });
    let memory = Incompatible::MemoryLow {
        free: ByteCount(1),
        floor: ByteCount(2),
    };
    let round = Incompatible::RoundOver(RoundNo(1));
    let blocked = Incompatible::HarnessBlocked(harness);
    let allowed = Incompatible::NothingAllowed;
    // A rated effort that no allowed model of the chief's tier offers: R5's Known limits. The
    // router names it by rule 1, and only a setting clears it.
    let no_level = Incompatible::NoEffortInRange;
    let queued = Queued { expected: None };
    let rows: Vec<(Vec<&Incompatible>, DriverWait)> = vec![
        (vec![&budget], Budget),
        (vec![&cooling], queued),
        (vec![&memory], queued),
        (vec![&round], RoundEnd),
        (vec![&blocked], Harness),
        (vec![&allowed], Setting),
        (vec![&no_level], Setting),
        (vec![], Setting),
        (vec![&budget, &cooling], Budget),
        (vec![&cooling, &budget], Budget),
        (vec![&budget, &round], Budget),
        (vec![&round, &budget], Budget),
        (vec![&budget, &blocked], Budget),
        (vec![&blocked, &budget], Budget),
        (vec![&budget, &allowed], Budget),
        (vec![&allowed, &budget], Budget),
        (vec![&cooling, &round], queued),
        (vec![&round, &cooling], queued),
        (vec![&memory, &blocked], queued),
        (vec![&blocked, &memory], queued),
        (vec![&cooling, &no_level], queued),
        (vec![&no_level, &cooling], queued),
        (vec![&round, &blocked], RoundEnd),
        (vec![&blocked, &round], RoundEnd),
        (vec![&round, &allowed], RoundEnd),
        (vec![&allowed, &round], RoundEnd),
        (vec![&blocked, &allowed], Harness),
        (vec![&allowed, &blocked], Harness),
        (vec![&blocked, &no_level], Harness),
        (vec![&no_level, &blocked], Harness),
    ];
    let wrong: Vec<_> = rows
        .into_iter()
        .filter_map(|(why, want)| {
            let why: Vec<Incompatible> = why.into_iter().cloned().collect();
            let got = DriverWait::of(&why);
            (got != want).then_some((why, want, got))
        })
        .collect();
    assert!(wrong.is_empty(), "answered wrongly: {wrong:#?}");
}

#[test]
fn an_agent_waiting_for_a_driver_is_stuck_only_when_every_reason_needs_a_setting() {
    let f = fernleaf();
    let reasons = every_reason();
    let mut wrong = Vec::new();
    for a in &reasons {
        for b in &reasons {
            let mut log = LogBuilder::after(f.log.clone());
            log.push(
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: f.backend,
                    event: AgentEvent::NoDriver(vec![a.clone(), b.clone()]),
                },
            );
            let listed = has(log.state(), Key::NoDriver(f.backend));
            if listed != (only_a_setting(a) && only_a_setting(b)) {
                wrong.push((a.clone(), b.clone(), listed));
            }
        }
    }
    assert!(wrong.is_empty(), "listed wrongly: {wrong:#?}");
}

/// Ends the chief's live drivers as a restart does, which counts as no failure.
fn chief_without_drivers(f: &x100_core::testing::Fernleaf) -> LogBuilder {
    use x100_core::driver::{DriverEvent, Failure};
    let mut b = LogBuilder::after(f.log.clone());
    let live: Vec<DriverId> = b
        .state()
        .drivers()
        .filter(|d| d.driver.agent == f.ceo && d.state.is_live())
        .map(|d| d.driver.id)
        .collect();
    for driver in live {
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver,
                event: DriverEvent::Failed(Failure::DaemonRestarted),
            },
        );
    }
    b
}

fn on_of(s: &ProjectState) -> x100_core::harness::HarnessModel {
    let d = &s.drivers().next().expect("fernleaf has drivers").driver;
    x100_core::harness::HarnessModel {
        harness: d.harness,
        model: d.model.clone(),
    }
}

/// `agent`'s wait for a driver reaches its deadline: the job is scheduled when the wait begins
/// and fires later, as the daemon's clock fires it.
fn driver_wait_deadline_passes(b: &mut LogBuilder, agent: x100_core::id::AgentId) {
    let due = b.now() + Duration::from_secs(60);
    let job = b.schedule_routine(
        Schedule::Once { at: due },
        ProjectRoutine::DriverWaitDeadline { agent },
    );
    b.advance(Duration::from_secs(60));
    let at = b.now();
    b.push(
        Actor::Daemon,
        ProjectEvent::Job {
            job,
            event: x100_core::job::JobEvent::Fired { at },
        },
    );
}

/// The owner's rule: infrastructure never fails a task. A wait for a driver that passes its
/// deadline leaves the agent waiting with its task in progress, listed with the reasons since the
/// wait began, until a driver is found.
#[test]
fn an_agent_that_waited_for_a_driver_past_its_deadline_is_listed_until_a_driver_is_found() {
    use x100_core::driver::StartReason;
    use x100_core::inbox::InboxItem;
    let f = fernleaf();
    let mut b = chief_without_drivers(&f);
    let late = Key::WaitedTooLong(f.ceo);
    b.deliver(
        f.ceo,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    let why = vec![Incompatible::HarnessBlocked(on_of(b.state()).harness)];
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.ceo,
            event: AgentEvent::NoDriver(why.clone()),
        },
    );
    let began = b.now();
    let open_before = b.state().agent(f.ceo).unwrap().open_tasks.clone();
    assert!(!has(b.state(), late), "the wait is not yet too long");
    driver_wait_deadline_passes(&mut b, f.ceo);
    let s = b.state();
    let item = s
        .waiting()
        .into_iter()
        .find(|w| w.key() == late)
        .expect("an agent waiting past its deadline is listed");
    assert_eq!(
        item,
        x100_core::fold::Waiting {
            kind: WaitingKind::Stuck {
                agent: f.ceo,
                why: Stuck::WaitedTooLong { why: why.clone() }
            },
            since: began,
        }
    );
    let chief = s.agent(f.ceo).unwrap();
    assert_eq!(
        chief.state,
        x100_core::agent::AgentState::Waiting(x100_core::agent::Waiting::ForDriver(why)),
        "it goes on waiting"
    );
    assert_eq!(chief.open_tasks, open_before, "its tasks stay with it");
    // A driver is found: the wait ends, and the item with it.
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.ceo,
            event: AgentEvent::DriverFound,
        },
    );
    let on = on_of(b.state());
    b.start_driver(
        f.ceo,
        on,
        x100_core::effort::Effort::High,
        StartReason::Wake,
    );
    assert!(!has(b.state(), late), "{:?}", keys(b.state()));
}

#[test]
fn an_agent_whose_drivers_failed_three_times_waits_until_a_turn_of_its_ends() {
    use x100_core::driver::{DriverEvent, Failure, StartReason};
    use x100_core::inbox::InboxItem;
    let f = fernleaf();
    let mut b = chief_without_drivers(&f);
    let on = on_of(b.state());
    let fail = |b: &mut LogBuilder, agent, failure: Failure| {
        let d = b.start_driver(
            agent,
            on.clone(),
            x100_core::effort::Effort::High,
            StartReason::Wake,
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver: d,
                event: DriverEvent::Failed(failure),
            },
        );
    };
    // The chief is on the builder's brief: three failures hold it, and the brief stays with it,
    // since nothing about the work failed. It is listed with the brief and the last failure in
    // the daemon's own words.
    let brief = b
        .state()
        .current_task(f.ceo)
        .expect("the chief's brief")
        .task
        .id;
    b.deliver(
        f.ceo,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    fail(&mut b, f.ceo, Failure::StreamBroke);
    fail(&mut b, f.ceo, Failure::StreamBroke);
    let last = Failure::Error {
        detail: "could not create the worktree: No space left on device".into(),
        provider: None,
    };
    fail(&mut b, f.ceo, last.clone());
    let stuck = |b: &LogBuilder, agent| {
        b.state()
            .waiting()
            .into_iter()
            .find(|w| w.key() == Key::DriversFailed(agent))
            .map(|w| w.kind)
    };
    let held = WaitingKind::Stuck {
        agent: f.ceo,
        why: Stuck::DriversFailed {
            failures: 3,
            task: Some(brief),
            last: last.clone(),
            retry_at: None,
        },
    };
    assert_eq!(
        stuck(&b, f.ceo),
        Some(held.clone()),
        "{:?}",
        keys(b.state())
    );
    assert!(
        matches!(
            b.state().task(brief).unwrap().state,
            TaskState::InProgress(_)
        ),
        "the brief stays with the chief"
    );
    // Word that its own turn failed is no reason to try again, and leaves it listed.
    b.deliver(
        f.ceo,
        InboxItem::TurnFailed {
            task: Some(brief),
            failure: last.clone(),
            redoing: vec![],
        },
    );
    assert_eq!(stuck(&b, f.ceo), Some(held));
    // The daemon's own retry is listed with it.
    let retry_at = x100_core::time::Timestamp::from_millis(9_000_000_000_000);
    b.push(
        Actor::Daemon,
        ProjectEvent::JobScheduled(x100_core::job::Job {
            id: x100_core::id::JobId::from_u128(0x7e7),
            when: x100_core::job::Schedule::Once { at: retry_at },
            does: x100_core::job::ProjectJob::Routine(
                x100_core::job::ProjectRoutine::RetryDrivers { agent: f.ceo },
            ),
        }),
    );
    assert_eq!(
        stuck(&b, f.ceo),
        Some(WaitingKind::Stuck {
            agent: f.ceo,
            why: Stuck::DriversFailed {
                failures: 3,
                task: Some(brief),
                last,
                retry_at: Some(retry_at),
            },
        })
    );

    // An agent on no task, with something unread.
    let agent = b
        .state()
        .agents()
        .find(|a| {
            a.id != f.ceo
                && a.state != x100_core::agent::AgentState::Retired
                && b.state().current_task(a.id).is_none()
                && a.drivers
                    .iter()
                    .all(|d| !b.state().driver(*d).unwrap().state.is_live())
        })
        .map(|a| a.id)
        .expect("an agent on no task in Fernleaf");
    let failed = Key::DriversFailed(agent);
    b.deliver(
        agent,
        InboxItem::Message {
            message: f.lead_question,
        },
    );
    fail(&mut b, agent, Failure::StreamBroke);
    fail(&mut b, agent, Failure::StreamBroke);
    // A restart is not the driver failing, and does not count.
    fail(&mut b, agent, Failure::DaemonRestarted);
    assert!(!has(b.state(), failed), "two failures are not three");
    fail(&mut b, agent, Failure::ProcessExited { code: Some(1) });
    let item = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == failed)
        .expect("three failures in a row with what reached it unread are listed");
    assert_eq!(
        item.kind,
        WaitingKind::Stuck {
            agent,
            why: Stuck::DriversFailed {
                failures: 3,
                task: None,
                last: Failure::ProcessExited { code: Some(1) },
                retry_at: None,
            }
        }
    );
    // Something new reaching it is a reason to try again; failing once more stops it again.
    b.deliver(
        agent,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    assert!(!has(b.state(), failed), "it tries again");
    fail(&mut b, agent, Failure::StreamBroke);
    assert!(has(b.state(), failed), "and stops again");
    // A driver that gets a turn through takes it off.
    let d = b.start_driver(
        agent,
        on,
        x100_core::effort::Effort::High,
        StartReason::Wake,
    );
    assert!(!has(b.state(), failed), "a live driver is trying");
    b.turn(d, 10, |_| {});
    assert!(!has(b.state(), failed), "{:?}", keys(b.state()));
}

/// A harness with no program or no login is listed at once; a refused key only once the builder
/// is told it outlasted the daemon's tries, and a refusal for another reason after that is
/// listed again at once.
#[test]
fn a_blocked_harness_is_the_daemons_item_while_a_project_allows_it() {
    use x100_core::event::DaemonEvent;
    use x100_core::fold::DaemonState;
    use x100_core::harness::Blocked;
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).unwrap();
    let mut daemon = x100_core::testing::daemon_log(x100_core::time::Timestamp::from_millis(1));
    let harness = project.drivers().next().unwrap().driver.harness;
    let mut push = |event: DaemonEvent| {
        let seq = x100_core::event::Seq(daemon.len() as u64 + 1);
        let at = daemon.last().unwrap().at;
        daemon.push(x100_core::event::Envelope {
            seq,
            at,
            by: Actor::Daemon,
            event,
        });
        DaemonState::fold(&daemon).unwrap()
    };
    let keys = |d: &DaemonState, p: &ProjectState| -> Vec<Key> {
        d.waiting([p]).iter().map(|w| w.key()).collect()
    };
    let d = push(DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::ProgramMissing,
    });
    assert_eq!(keys(&d, &project), vec![Key::Harness(harness)]);
    assert!(
        keys(&d, &ProjectState::default()).is_empty(),
        "no project allows it"
    );
    let d = push(DaemonEvent::HarnessUnblocked { harness });
    assert!(keys(&d, &project).is_empty(), "a try worked");

    let d = push(DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::KeyRefused,
    });
    assert!(keys(&d, &project).is_empty(), "the daemon tries it first");
    let d = push(DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::KeyRefused,
    });
    assert!(!d.is_blocked(harness).unwrap().told);
    let d = push(DaemonEvent::HarnessStillBlocked { harness });
    assert_eq!(keys(&d, &project), vec![Key::Harness(harness)]);
    let d = push(DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::KeyRefused,
    });
    assert!(d.is_blocked(harness).unwrap().told, "the same reason again");
    let d = push(DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::LoginNeeded,
    });
    assert!(!d.is_blocked(harness).unwrap().told, "a new reason");
    assert_eq!(keys(&d, &project), vec![Key::Harness(harness)]);
    let d = push(DaemonEvent::HarnessUnblocked { harness });
    assert!(keys(&d, &project).is_empty(), "a try worked");
}

#[test]
fn the_builders_own_task_given_up_waits_until_the_builder_writes_to_the_chief() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let report = Report {
        outcome: Outcome::Failed(TaskFailure::NoProgress { turns: 5 }),
        summary: "It took 5 turns in a row without reporting or waiting.".into(),
        shown: Default::default(),
        change: None,
        coverage: Vec::new(),
    };
    b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task: f.brief,
            event: TaskEvent::Reported(report),
        },
    );
    let gave_up = Key::GaveUp(f.brief);
    assert!(has(b.state(), gave_up), "{:?}", keys(b.state()));
    // Something else happens in the chat: the chief's own message does not take it off.
    b.push(
        Actor::Agent(f.ceo),
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(90),
            route: Route::CeoToBuilder,
            body: "The brief stalled.".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
    );
    assert!(has(b.state(), gave_up));
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(91),
            route: Route::BuilderToCeo,
            body: "Start it over, smaller.".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
    );
    assert!(!has(b.state(), gave_up), "{:?}", keys(b.state()));
}

/// With R3's team changes: a retired agent is never listed as stuck, and one a revert brings back
/// is not listed for what came before its retirement, though what reached it then still waits
/// unread in its inbox for its next driver: its drivers' failures end with its retirement, and so
/// does its wait for a driver past its deadline.
#[test]
fn an_agent_retired_and_brought_back_by_a_revert_is_not_listed_for_what_came_before() {
    use x100_core::driver::{DriverEvent, Failure, StartReason};
    use x100_core::inbox::InboxItem;
    let f = fernleaf();
    let mut b = chief_without_drivers(&f);
    let on = on_of(b.state());
    let agent = b
        .state()
        .agents()
        .find(|a| {
            a.id != f.ceo
                && a.state == x100_core::agent::AgentState::Idle
                && a.open_tasks.is_empty()
                && a.drivers
                    .iter()
                    .all(|d| !b.state().driver(*d).unwrap().state.is_live())
        })
        .map(|a| a.id)
        .expect("an idle agent on no task in Fernleaf");
    b.deliver(
        agent,
        InboxItem::Message {
            message: f.lead_question,
        },
    );
    for _ in 0..3 {
        let d = b.start_driver(
            agent,
            on.clone(),
            x100_core::effort::Effort::High,
            StartReason::Wake,
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver: d,
                event: DriverEvent::Failed(Failure::StreamBroke),
            },
        );
    }
    let why = vec![Incompatible::HarnessBlocked(on.harness)];
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::NoDriver(why),
        },
    );
    driver_wait_deadline_passes(&mut b, agent);
    assert!(
        has(b.state(), Key::DriversFailed(agent)),
        "{:?}",
        keys(b.state())
    );
    assert!(
        has(b.state(), Key::WaitedTooLong(agent)),
        "{:?}",
        keys(b.state())
    );

    // Retired, as an approved change before R3 appended it, once idle: never listed as stuck.
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WentIdle,
        },
    );
    b.push(
        Actor::Agent(f.ceo),
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::Retired,
        },
    );
    let stuck = |s: &ProjectState| {
        s.waiting()
            .into_iter()
            .filter(|w| matches!(w.kind, WaitingKind::Stuck { agent: a, .. } if a == agent))
            .count()
    };
    assert_eq!(stuck(b.state()), 0, "{:?}", keys(b.state()));

    // Brought back by the builder's revert, with the old message still unread.
    let retired = b.state().team_history().last().unwrap().seq;
    let undo = b.state().revert(retired).expect("revertible");
    b.push(Actor::Builder, ProjectEvent::TeamChanged(undo));
    let s = b.state();
    assert!(!s.project().unwrap().team.is_retired(agent));
    assert!(s.agent(agent).unwrap().inbox.waiting().next().is_some());
    assert_eq!(stuck(s), 0, "{:?}", keys(s));
}

/// An assignee's own failed report waits for its delegator as one the daemon made does: listed
/// until the delegator reviews it, and gone after.
#[test]
fn a_failed_report_waits_until_its_delegator_reviews_it() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let failure = TaskFailure::Assignee {
        reason: "The schema needs a decision I cannot make.".into(),
    };
    let report = Report {
        outcome: Outcome::Failed(failure.clone()),
        summary: "Stopped at the schema.".into(),
        shown: Default::default(),
        change: None,
        coverage: Vec::new(),
    };
    b.push(
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(report),
        },
    );
    let listed: Vec<_> = b
        .state()
        .waiting()
        .into_iter()
        .filter(|w| w.key() == Key::GaveUp(f.api))
        .map(|w| w.kind)
        .collect();
    assert_eq!(
        listed,
        vec![WaitingKind::Stuck {
            agent: f.backend,
            why: Stuck::GaveUp {
                task: f.api,
                failure,
                builders: false,
            },
        }]
    );
    // A message in the chat is no review.
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(92),
            route: Route::BuilderToCeo,
            body: "How is the API going?".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
    );
    assert!(has(b.state(), Key::GaveUp(f.api)), "{:?}", keys(b.state()));
    b.push(
        Actor::Agent(f.tech),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reviewed(Verdict::SendBack {
                note: "Pick the simpler schema.".into(),
                effort: None,
            }),
        },
    );
    assert!(!has(b.state(), Key::GaveUp(f.api)), "{:?}", keys(b.state()));
}

/// The watchdog's nudge to a manager about an agent waiting for a driver lists the agent for the
/// builder too, until its wait ends; the nudge is what the manager was last told.
#[test]
fn an_agent_the_watchdog_told_its_manager_of_is_listed_as_waiting_too_long() {
    use x100_core::inbox::InboxItem;
    use x100_core::stuck::{StuckKey, StuckWork};
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let why = vec![Incompatible::MachineFull {
        machine: x100_core::id::MachineId::from_u128(1),
    }];
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::NoDriver(why.clone()),
        },
    );
    let since = b.now();
    let late = Key::WaitedTooLong(f.backend);
    assert!(!has(b.state(), late), "a queue for capacity is not listed");
    let manager = b.state().project().unwrap().team.parent(f.backend).unwrap();
    b.advance(Duration::from_secs(3600));
    let at = b.now();
    b.deliver(
        manager,
        InboxItem::Stuck {
            at,
            work: vec![StuckWork::Driver {
                agent: f.backend,
                held: false,
                since,
            }],
        },
    );
    let told = b.state().stuck_told(manager).expect("the manager was told");
    assert_eq!(
        told.keys.iter().copied().collect::<Vec<_>>(),
        [StuckKey::Driver(f.backend)]
    );
    let item = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == late)
        .expect("listed for the builder");
    assert_eq!(
        item.kind,
        WaitingKind::Stuck {
            agent: f.backend,
            why: Stuck::WaitedTooLong { why }
        }
    );
    assert_eq!(item.since, since);
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::DriverFound,
        },
    );
    assert!(!has(b.state(), late), "{:?}", keys(b.state()));
}
