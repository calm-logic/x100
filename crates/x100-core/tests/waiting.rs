use std::time::Duration;

use x100_core::action::{ActionKind, ClassifiedBy, Request};
use x100_core::agent::AgentEvent;
use x100_core::control::{Stop, StopTarget};
use x100_core::event::ProjectEvent;
use x100_core::fold::{Key, ProjectState, Stuck, WaitingKind};
use x100_core::job::{JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::Incompatible;
use x100_core::run::Lease;
use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure, TaskState, Verdict};
use x100_core::testing::{LogBuilder, fernleaf};

fn keys(s: &ProjectState) -> Vec<Key> {
    s.waiting().iter().map(|w| w.key()).collect()
}

fn has(s: &ProjectState, key: Key) -> bool {
    keys(s).contains(&key)
}

fn some_lease(s: &ProjectState) -> Lease {
    s.leases().next().expect("fernleaf has connections").lease
}

#[test]
fn a_spent_budget_and_a_question_wait_until_the_budget_is_raised_and_the_builder_answers() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let marketing = Key::Budget;
    let question = Key::Question(f.budget_question);
    assert!(!has(b.state(), marketing), "{:?}", keys(b.state()));
    b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::Budget(Money::from_dollars(5))),
    );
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

    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(77),
            route: Route::BuilderToLead,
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
    assert!(!has(b.state(), marketing), "{:?}", keys(b.state()));
}

#[test]
fn only_the_builders_reply_answers_a_question_of_the_leads() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let question = f.budget_question;
    let worker = b.state().agents().find(|a| a.id != f.lead).unwrap().id;
    let is_open = |s: &ProjectState| {
        let waits = has(s, Key::Question(question));
        assert_eq!(
            s.open_questions().any(|m| m.message.id == question),
            waits,
            "one rule for both"
        );
        assert_eq!(s.message(question).unwrap().is_answered_question(), !waits);
        waits
    };
    let between = Route::Between {
        from: f.lead,
        to: worker,
    };
    for (id, by, route, open) in [
        (91, Actor::Agent(f.lead), Route::LeadToBuilder, true),
        (92, Actor::Agent(f.lead), between, true),
        (93, Actor::Builder, Route::BuilderToLead, false),
        (94, Actor::Agent(f.lead), Route::LeadToBuilder, false),
    ] {
        let id = x100_core::id::MessageId::from_u128(id);
        b.push(
            by,
            ProjectEvent::MessageSent(Message {
                id,
                route,
                body: "About the budget.".into(),
                attachments: vec![],
                in_reply_to: Some(question),
                question: None,
            }),
        );
        assert_eq!(is_open(b.state()), open, "after {route:?}");
        let sent = &b.state().message(id).unwrap().message;
        assert_eq!(sent.in_reply_to, Some(question), "the reference is kept");
    }
    assert_eq!(
        b.state().message(question).unwrap().reply,
        Some(x100_core::id::MessageId::from_u128(93))
    );
}

#[test]
fn every_question_of_the_leads_waits_until_the_builder_answers_it() {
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
            Route::BuilderToLead => Actor::Builder,
            _ => Actor::Agent(f.lead),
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
    let waited = f.budget_question;
    let revoke = say(
        &mut b,
        81,
        Route::LeadToBuilder,
        "Which revoke case comes first?",
        None,
    );
    say(&mut b, 82, Route::LeadToBuilder, "The header is in.", None);
    say(
        &mut b,
        83,
        Route::LeadToBuilder,
        "Shall I go on with the footer? No reply needed: I will unless you say.",
        None,
    );
    say(
        &mut b,
        84,
        Route::LeadToBuilder,
        "The layout is at https://x100.dev/page?id=3 now.",
        None,
    );
    let disk = say(
        &mut b,
        85,
        Route::LeadToBuilder,
        "Is the disk alert still on?",
        None,
    );
    assert_eq!(questions(b.state()), [waited, revoke, disk]);
    assert_eq!(open(b.state()), [waited, revoke, disk], "one rule for both");

    say(&mut b, 89, Route::BuilderToLead, "A separate task.", None);
    assert_eq!(questions(b.state()), [waited, revoke, disk]);
    say(
        &mut b,
        90,
        Route::BuilderToLead,
        "It is off now.",
        Some(disk),
    );
    assert_eq!(questions(b.state()), [waited, revoke]);
    say(
        &mut b,
        91,
        Route::BuilderToLead,
        "Spend what it needs.",
        Some(waited),
    );
    assert_eq!(questions(b.state()), [revoke]);
    say(
        &mut b,
        92,
        Route::BuilderToLead,
        "The admin's first.",
        Some(revoke),
    );
    assert!(questions(b.state()).is_empty());
}

#[test]
fn a_held_action_and_a_held_merge_wait_until_decided() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let lease = some_lease(b.state());
    let held = b.held(
        f.backend,
        Request::Command {
            lease,
            command: "rm -rf dist".into(),
        },
        ActionKind::DeleteData,
        ClassifiedBy::Rules,
        "deletes files",
    );
    let merge = b.held(
        f.tech,
        Request::Merge {
            run: x100_core::id::RunId::from_u128(0x6d),
            task: Some(f.api),
        },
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
fn a_stuck_agent_waits_until_a_connection_is_found_or_its_report_is_reviewed() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::NoRoom(vec![Incompatible::NothingAllowed]),
        },
    );
    let since = b.now();
    let item = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == Key::NoRoom(f.backend))
        .expect("an agent no setting lets run is stuck");
    assert_eq!(item.since, since);
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::NoRoom(vec![Incompatible::MemoryLow {
                free: x100_core::capacity::ByteCount(1),
                floor: x100_core::capacity::ByteCount(2),
            }]),
        },
    );
    assert!(!has(b.state(), Key::NoRoom(f.backend)));
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.backend,
            event: AgentEvent::RoomFound,
        },
    );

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
        .leases()
        .any(|d| d.state == x100_core::run::LeaseState::Running);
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
            lease: some_lease(b.state()),
        },
    );
    let room_wait = b.schedule_routine(
        Schedule::Once { at: soon },
        ProjectRoutine::RoomWaitDeadline { agent: f.backend },
    );
    let wake = x100_core::id::JobId::from_u128(91);
    b.push(
        Actor::Agent(f.lead),
        ProjectEvent::JobScheduled(x100_core::job::Job {
            id: wake,
            when: Schedule::Once { at: soon },
            does: ProjectJob::Wake {
                scheduled_by: f.lead,
                agent: f.lead,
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

    b.advance(Duration::from_secs(3600));
    let late_at = b.now() + Duration::from_secs(600);
    let late = b.schedule_routine(
        Schedule::Once { at: late_at },
        ProjectRoutine::RoomWaitDeadline { agent: f.frontend },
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
    assert!(before.iter().any(|(j, ..)| *j == room_wait));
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
        Incompatible::Budget,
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
    ]
}

fn only_a_setting(w: &Incompatible) -> bool {
    matches!(
        w,
        Incompatible::NoEffortInRange | Incompatible::NothingAllowed
    )
}

#[test]
fn what_a_wait_for_a_connection_waits_for_is_decided_by_its_reasons_in_a_fixed_order() {
    use x100_core::capacity::ByteCount;
    use x100_core::harness::{HarnessModel, ModelName};
    use x100_core::id::HarnessId;
    use x100_core::run::RoomWait::{self, *};
    let harness = HarnessId::from_u128(1);
    let budget = Incompatible::Budget;
    let cooling = Incompatible::CoolingOff(HarnessModel {
        harness,
        model: ModelName("m".into()),
    });
    let memory = Incompatible::MemoryLow {
        free: ByteCount(1),
        floor: ByteCount(2),
    };
    let blocked = Incompatible::HarnessBlocked(harness);
    let allowed = Incompatible::NothingAllowed;
    let no_level = Incompatible::NoEffortInRange;
    let queued = Queued { expected: None };
    let rows: Vec<(Vec<&Incompatible>, RoomWait)> = vec![
        (vec![&budget], Budget),
        (vec![&cooling], queued),
        (vec![&memory], queued),
        (vec![&blocked], Harness),
        (vec![&allowed], Setting),
        (vec![&no_level], Setting),
        (vec![], Setting),
        (vec![&budget, &cooling], Budget),
        (vec![&cooling, &budget], Budget),
        (vec![&budget, &blocked], Budget),
        (vec![&blocked, &budget], Budget),
        (vec![&budget, &allowed], Budget),
        (vec![&allowed, &budget], Budget),
        (vec![&memory, &blocked], queued),
        (vec![&blocked, &memory], queued),
        (vec![&cooling, &no_level], queued),
        (vec![&no_level, &cooling], queued),
        (vec![&blocked, &allowed], Harness),
        (vec![&allowed, &blocked], Harness),
        (vec![&blocked, &no_level], Harness),
        (vec![&no_level, &blocked], Harness),
    ];
    let wrong: Vec<_> = rows
        .into_iter()
        .filter_map(|(why, want)| {
            let why: Vec<Incompatible> = why.into_iter().cloned().collect();
            let got = RoomWait::of(&why);
            (got != want).then_some((why, want, got))
        })
        .collect();
    assert!(wrong.is_empty(), "answered wrongly: {wrong:#?}");
}

#[test]
fn an_agent_waiting_for_a_connection_is_stuck_only_when_every_reason_needs_a_setting() {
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
                    event: AgentEvent::NoRoom(vec![a.clone(), b.clone()]),
                },
            );
            let listed = has(log.state(), Key::NoRoom(f.backend));
            if listed != (only_a_setting(a) && only_a_setting(b)) {
                wrong.push((a.clone(), b.clone(), listed));
            }
        }
    }
    assert!(wrong.is_empty(), "listed wrongly: {wrong:#?}");
}

fn lead_without_leases(f: &x100_core::testing::Fernleaf) -> LogBuilder {
    use x100_core::run::{Failure, LeaseEvent};
    let mut b = LogBuilder::after(f.log.clone());
    let live: Vec<Lease> = b
        .state()
        .leases()
        .filter(|d| d.run.agent == f.lead && d.state.is_live())
        .map(|d| d.lease)
        .collect();
    for lease in live {
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::Failed(Failure::DaemonRestarted),
            },
        );
    }
    b
}

fn on_of(s: &ProjectState) -> x100_core::harness::HarnessModel {
    let d = &s.leases().next().expect("fernleaf has connections").grant;
    x100_core::harness::HarnessModel {
        harness: d.harness,
        model: d.model.clone(),
    }
}

fn room_wait_deadline_passes(b: &mut LogBuilder, agent: x100_core::id::AgentId) {
    let due = b.now() + Duration::from_secs(60);
    let job = b.schedule_routine(
        Schedule::Once { at: due },
        ProjectRoutine::RoomWaitDeadline { agent },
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

#[test]
fn an_agent_that_waited_for_a_connection_past_its_deadline_is_listed_until_a_connection_is_found() {
    use x100_core::inbox::InboxItem;
    use x100_core::run::LeaseStart;
    let f = fernleaf();
    let mut b = lead_without_leases(&f);
    let late = Key::WaitedTooLong(f.lead);
    b.deliver(
        f.lead,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    let why = vec![Incompatible::HarnessBlocked(on_of(b.state()).harness)];
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.lead,
            event: AgentEvent::NoRoom(why.clone()),
        },
    );
    let began = b.now();
    let open_before = b.state().agent(f.lead).unwrap().open_tasks.clone();
    assert!(!has(b.state(), late), "the wait is not yet too long");
    room_wait_deadline_passes(&mut b, f.lead);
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
                agent: f.lead,
                why: Stuck::WaitedTooLong { why: why.clone() }
            },
            since: began,
        }
    );
    let project_lead = s.agent(f.lead).unwrap();
    assert_eq!(
        project_lead.state,
        x100_core::agent::AgentState::Waiting(x100_core::agent::Waiting::ForRoom(why)),
        "it goes on waiting"
    );
    assert_eq!(
        project_lead.open_tasks, open_before,
        "its tasks stay with it"
    );
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: f.lead,
            event: AgentEvent::RoomFound,
        },
    );
    let on = on_of(b.state());
    b.grant_lease(
        f.lead,
        on,
        x100_core::effort::Effort::High,
        LeaseStart::Wake,
    );
    assert!(!has(b.state(), late), "{:?}", keys(b.state()));
}

#[test]
fn an_agent_whose_connections_failed_three_times_waits_until_a_turn_of_its_ends() {
    use x100_core::inbox::InboxItem;
    use x100_core::run::{Failure, LeaseEvent, LeaseStart};
    let f = fernleaf();
    let mut b = lead_without_leases(&f);
    let on = on_of(b.state());
    let fail = |b: &mut LogBuilder, agent, failure: Failure| {
        let d = b.grant_lease(
            agent,
            on.clone(),
            x100_core::effort::Effort::High,
            LeaseStart::Wake,
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease: d,
                event: LeaseEvent::Failed(failure),
            },
        );
    };
    let brief = b
        .state()
        .current_task(f.lead)
        .expect("the project lead's brief")
        .task
        .id;
    b.deliver(
        f.lead,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    fail(&mut b, f.lead, Failure::StreamBroke);
    fail(&mut b, f.lead, Failure::StreamBroke);
    let last = Failure::Error {
        detail: "could not create the worktree: No space left on device".into(),
        provider: None,
    };
    fail(&mut b, f.lead, last.clone());
    let stuck = |b: &LogBuilder, agent| {
        b.state()
            .waiting()
            .into_iter()
            .find(|w| w.key() == Key::ConnectionsFailed(agent))
            .map(|w| w.kind)
    };
    let held = WaitingKind::Stuck {
        agent: f.lead,
        why: Stuck::ConnectionsFailed {
            failures: 3,
            task: Some(brief),
            last: last.clone(),
            retry_at: None,
        },
    };
    assert_eq!(
        stuck(&b, f.lead),
        Some(held.clone()),
        "{:?}",
        keys(b.state())
    );
    assert!(
        matches!(
            b.state().task(brief).unwrap().state,
            TaskState::InProgress(_)
        ),
        "the brief stays with the project lead"
    );
    b.deliver(
        f.lead,
        InboxItem::TurnFailed {
            task: Some(brief),
            failure: last.clone(),
            redoing: vec![],
        },
    );
    assert_eq!(stuck(&b, f.lead), Some(held));
    let retry_at = x100_core::time::Timestamp::from_millis(9_000_000_000_000);
    b.push(
        Actor::Daemon,
        ProjectEvent::JobScheduled(x100_core::job::Job {
            id: x100_core::id::JobId::from_u128(0x7e7),
            when: x100_core::job::Schedule::Once { at: retry_at },
            does: x100_core::job::ProjectJob::Routine(x100_core::job::ProjectRoutine::RetryHeld {
                agent: f.lead,
            }),
        }),
    );
    assert_eq!(
        stuck(&b, f.lead),
        Some(WaitingKind::Stuck {
            agent: f.lead,
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task: Some(brief),
                last,
                retry_at: Some(retry_at),
            },
        })
    );

    let agent = b
        .state()
        .agents()
        .find(|a| {
            a.id != f.lead
                && a.state != x100_core::agent::AgentState::Retired
                && b.state().current_task(a.id).is_none()
                && a.leases
                    .iter()
                    .all(|d| !b.state().lease(*d).unwrap().state.is_live())
        })
        .map(|a| a.id)
        .expect("an agent on no task in Fernleaf");
    let failed = Key::ConnectionsFailed(agent);
    b.deliver(
        agent,
        InboxItem::Message {
            message: f.lead_question,
        },
    );
    fail(&mut b, agent, Failure::StreamBroke);
    fail(&mut b, agent, Failure::StreamBroke);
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
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task: None,
                last: Failure::ProcessExited { code: Some(1) },
                retry_at: None,
            }
        }
    );
    b.deliver(
        agent,
        InboxItem::Message {
            message: f.budget_question,
        },
    );
    assert!(!has(b.state(), failed), "it tries again");
    fail(&mut b, agent, Failure::StreamBroke);
    assert!(has(b.state(), failed), "and stops again");
    let d = b.grant_lease(agent, on, x100_core::effort::Effort::High, LeaseStart::Wake);
    assert!(!has(b.state(), failed), "a live connection is trying");
    b.turn(d, 10, |_| {});
    assert!(!has(b.state(), failed), "{:?}", keys(b.state()));
}

#[test]
fn a_blocked_harness_is_the_daemons_item_while_a_project_allows_it() {
    use x100_core::event::DaemonEvent;
    use x100_core::fold::DaemonState;
    use x100_core::harness::Blocked;
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).unwrap();
    let mut daemon = x100_core::testing::daemon_log(x100_core::time::Timestamp::from_millis(1));
    let harness = project.leases().next().unwrap().grant.harness;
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
fn the_builders_own_task_given_up_waits_until_the_builder_writes_to_the_lead() {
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
    b.push(
        Actor::Agent(f.lead),
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(90),
            route: Route::LeadToBuilder,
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
            route: Route::BuilderToLead,
            body: "Start it over, smaller.".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
    );
    assert!(!has(b.state(), gave_up), "{:?}", keys(b.state()));
}

#[test]
fn a_retired_agent_is_not_listed_for_what_came_before() {
    use x100_core::inbox::InboxItem;
    use x100_core::run::{Failure, LeaseEvent, LeaseStart};
    let f = fernleaf();
    let mut b = lead_without_leases(&f);
    let on = on_of(b.state());
    let agent = b
        .state()
        .agents()
        .find(|a| {
            a.id != f.lead
                && a.state == x100_core::agent::AgentState::Idle
                && a.open_tasks.is_empty()
                && a.leases
                    .iter()
                    .all(|d| !b.state().lease(*d).unwrap().state.is_live())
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
        let d = b.grant_lease(
            agent,
            on.clone(),
            x100_core::effort::Effort::High,
            LeaseStart::Wake,
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease: d,
                event: LeaseEvent::Failed(Failure::StreamBroke),
            },
        );
    }
    let why = vec![Incompatible::HarnessBlocked(on.harness)];
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::NoRoom(why),
        },
    );
    room_wait_deadline_passes(&mut b, agent);
    assert!(
        has(b.state(), Key::ConnectionsFailed(agent)),
        "{:?}",
        keys(b.state())
    );
    assert!(
        has(b.state(), Key::WaitedTooLong(agent)),
        "{:?}",
        keys(b.state())
    );

    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WentIdle,
        },
    );
    b.push(
        Actor::Agent(f.lead),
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
}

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
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: x100_core::id::MessageId::from_u128(92),
            route: Route::BuilderToLead,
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

#[test]
fn an_agent_the_watchdog_told_its_parent_of_is_listed_as_waiting_too_long() {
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
            event: AgentEvent::NoRoom(why.clone()),
        },
    );
    let since = b.now();
    let late = Key::WaitedTooLong(f.backend);
    assert!(!has(b.state(), late), "a queue for capacity is not listed");
    let manager = b.state().parent_of(f.backend).unwrap();
    b.advance(Duration::from_secs(3600));
    let at = b.now();
    b.deliver(
        manager,
        InboxItem::Stuck {
            at,
            work: vec![StuckWork::Room {
                agent: f.backend,
                held: false,
                since,
            }],
        },
    );
    let told = b.state().stuck_told(manager).expect("the parent was told");
    assert_eq!(
        told.keys.iter().copied().collect::<Vec<_>>(),
        [StuckKey::Room(f.backend)]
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
            event: AgentEvent::RoomFound,
        },
    );
    assert!(!has(b.state(), late), "{:?}", keys(b.state()));
}

#[test]
fn a_review_run_that_cannot_see_the_work_waits_on_the_builder_until_it_looks_again() {
    use x100_core::effort::Effort;
    use x100_core::event::{Envelope, Seq};
    use x100_core::fold::Act;
    use x100_core::inbox::InboxItem;
    use x100_core::run::{LeaseStart, RunEvent};
    use x100_core::task::ReviewState;

    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let mut opened = None;
    b.turn(f.backend_lease, 1_000, |b| {
        opened = Some(b.delegate(
            f.backend_lease,
            "Docs",
            "Write the docs",
            "Docs.",
            Effort::Low,
        ));
    });
    let (task, writer) = opened.expect("delegated");
    let on = x100_core::testing::sonnet();
    let lease = b.grant_lease(writer, on, Effort::Low, LeaseStart::NewTask { task });
    b.report(lease, task, "Docs written.");
    let run = b
        .state()
        .review_run_on(task)
        .expect("a Review run")
        .run
        .clone();
    let what = "The docs site answers 502.";
    let raise = ProjectEvent::Run {
        run: run.id,
        event: RunEvent::CannotSee { what: what.into() },
    };
    let refused = |b: &LogBuilder, by: Actor, event: ProjectEvent| {
        let mut s = b.state().clone();
        let next = Seq(s.seq().expect("a log").0 + 1);
        s.apply(&Envelope {
            seq: next,
            at: b.now(),
            by,
            event,
        })
        .is_err()
    };
    for by in [
        Actor::Agent(writer),
        Actor::Agent(f.backend),
        Actor::Builder,
        Actor::Daemon,
    ] {
        assert!(refused(&b, by, raise.clone()), "{by:?} raises nothing");
    }
    b.push(Actor::Agent(run.agent), raise.clone());
    assert!(
        refused(&b, Actor::Agent(run.agent), raise),
        "a run that waits on the builder raises nothing more"
    );

    let item = b
        .state()
        .waiting()
        .into_iter()
        .find(|w| w.key() == Key::CannotSee(run.id))
        .expect("the builder's item");
    assert_eq!(
        item.kind,
        WaitingKind::Stuck {
            agent: run.agent,
            why: Stuck::CannotSee {
                task,
                run: run.id,
                what: what.into(),
            },
        }
    );
    assert_eq!(
        item.acts(),
        [Act::LookAgain, Act::Approve, Act::Cancel, Act::LookAtAgent]
    );
    assert_eq!(item.builders_review(), Some(task));
    assert!(matches!(
        b.state().task(task).unwrap().state,
        TaskState::InReview(_, _, ReviewState::Requested)
    ));

    let look_again_on = |task: x100_core::id::TaskId, n: u128, note: &str| ProjectEvent::Agent {
        agent: run.agent,
        event: AgentEvent::Delivered {
            item: x100_core::id::InboxItemId::from_u128(0x1000 + n),
            what: InboxItem::LookAgain {
                task,
                note: note.into(),
            },
        },
    };
    let look_again = |n: u128, note: &str| look_again_on(task, n, note);
    assert!(
        refused(&b, Actor::Daemon, look_again(1, "Up.")),
        "only the builder answers it"
    );
    assert!(
        refused(
            &b,
            Actor::Builder,
            look_again_on(x100_core::id::TaskId::from_u128(0xdead), 4, "Up.")
        ),
        "an answer names the blocked run's own task"
    );
    b.push(Actor::Builder, look_again(2, "Up again."));
    assert!(!has(b.state(), Key::CannotSee(run.id)));
    assert!(
        b.state().review_run_on(task).unwrap().is_open(),
        "the same run goes on"
    );
    assert!(
        refused(&b, Actor::Builder, look_again(3, "Again.")),
        "nothing waits on the builder any more"
    );
}

#[derive(Clone, Copy)]
enum Opens {
    Question(u128),
    Hold,
}

fn opened_at(opens: &[(Opens, u64)]) -> (Vec<x100_core::event::Envelope<ProjectEvent>>, Vec<Key>) {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let lease = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .expect("the project lead is connected")
        .lease;
    let base = b.now() + Duration::from_secs(3_600);
    let opened: Vec<Key> = opens
        .iter()
        .map(|(what, _)| match what {
            Opens::Question(id) => {
                let id = x100_core::id::MessageId::from_u128(*id);
                b.push(
                    Actor::Agent(f.lead),
                    ProjectEvent::MessageSent(Message {
                        id,
                        route: Route::LeadToBuilder,
                        body: "Which one?".into(),
                        attachments: vec![],
                        in_reply_to: None,
                        question: None,
                    }),
                );
                Key::Question(id)
            }
            Opens::Hold => Key::Action(b.held(
                f.lead,
                Request::Command {
                    lease,
                    command: "mail --to all".into(),
                },
                ActionKind::SendOutside,
                ClassifiedBy::Rules,
                "It sends mail.",
            )),
        })
        .collect();
    let mut log = b.finish();
    for e in &mut log {
        let key = match &e.event {
            ProjectEvent::MessageSent(m) => Key::Question(m.id),
            ProjectEvent::ActionProposed(a) => Key::Action(a.id),
            _ => continue,
        };
        if let Some(i) = opened.iter().position(|k| *k == key) {
            e.at = base + Duration::from_millis(opens[i].1);
        }
    }
    (log, opened)
}

fn order_of(s: &ProjectState, among: &[Key]) -> Vec<Key> {
    let mut order = keys(s);
    order.retain(|k| among.contains(k));
    order
}

fn answer(log: Vec<x100_core::event::Envelope<ProjectEvent>>, question: Key) -> ProjectState {
    let Key::Question(question) = question else {
        panic!("only a question is answered: {question:?}");
    };
    let mut b = LogBuilder::after(log);
    b.builder_says("The first.", Some(question));
    b.state().clone()
}

#[test]
fn questions_asked_in_the_same_moment_wait_in_the_order_they_were_asked() {
    let (log, asked) = opened_at(&[
        (Opens::Question(900), 0),
        (Opens::Question(800), 0),
        (Opens::Question(850), 0),
    ]);
    let s = ProjectState::fold(&log).unwrap();
    assert_eq!(order_of(&s, &asked), asked);
    let s = answer(log, asked[0]);
    assert_eq!(order_of(&s, &asked), asked[1..]);
}

#[test]
fn a_clock_set_back_keeps_questions_in_the_order_asked_and_holds_in_theirs() {
    let (log, opened) = opened_at(&[
        (Opens::Hold, 7),
        (Opens::Question(900), 10),
        (Opens::Question(800), 5),
        (Opens::Hold, 12),
        (Opens::Hold, 6),
        (Opens::Question(700), 20),
    ]);
    let [hold_7, first, set_back, hold_12, hold_6, last] = opened[..] else {
        panic!("six items open: {opened:?}");
    };
    let s = ProjectState::fold(&log).unwrap();
    assert_eq!(
        order_of(&s, &opened),
        [hold_6, hold_7, first, set_back, hold_12, last]
    );
    let since = |key| {
        s.waiting()
            .into_iter()
            .find(|w| w.key() == key)
            .unwrap()
            .since
    };
    assert!(
        since(set_back) < since(first),
        "each item still says when the clock read it opened"
    );
    let s = answer(log, first);
    assert_eq!(
        order_of(&s, &opened),
        [set_back, hold_6, hold_7, hold_12, last]
    );
}

#[test]
fn a_question_asked_after_the_clock_was_set_back_moves_nothing_already_waiting() {
    let opens = [
        (Opens::Hold, 7),
        (Opens::Question(900), 10),
        (Opens::Hold, 12),
        (Opens::Question(800), 5),
    ];
    let before = {
        let (log, opened) = opened_at(&opens[..3]);
        order_of(&ProjectState::fold(&log).unwrap(), &opened)
    };
    let (log, opened) = opened_at(&opens);
    let mut after = order_of(&ProjectState::fold(&log).unwrap(), &opened);
    after.retain(|k| *k != opened[3]);
    assert_eq!(after, before);
}
