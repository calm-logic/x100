//! Capacity: a usage window that holds new work back while what is in flight and the agents that
//! coordinate go on, the machine's floors of free memory and disk, the order of the queue, and
//! what is recorded of a harness's reports.

mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{Agent, Position};
use x100_core::capacity::{Account, ByteCount, Priority, Room, UsageWindow};
use x100_core::driver::{DriverWait, Incompatible, Purpose};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::DaemonState;
use x100_core::harness::Login;
use x100_core::id::{AgentId, JobId, TaskId, TrialId};
use x100_core::job::{DaemonJob, Job, Schedule};
use x100_core::money::{Money, Percent};
use x100_core::objective::{Direction, Objective, Round, RoundEnd, RoundEvent, RoundNo};
use x100_core::party::{Actor, Party};
use x100_core::task::{Progress, TaskEvent};
use x100_core::testing::START;
use x100_core::time::Timestamp;
use x100_core::trial::Arm;
use x100_router::{Choice, Decision, Need, Rank, Role, choose, heard, rank, spent, window_reset};

const LOGIN: &str = "/home/builder/.claude";
const HOUR: Duration = Duration::from_secs(3600);
const WORKER: AgentId = AgentId::from_u128(3);

fn account() -> Account {
    Account::Login(Login(LOGIN.into()))
}

fn window(name: &str, used: u8, resets_in: Option<Duration>) -> UsageWindow {
    UsageWindow {
        name: name.into(),
        used: Percent::new(used).unwrap(),
        resets_at: resets_in.map(|d| START + d),
        models: None,
    }
}

/// The cheap harness on the builder's login, the dear one on a key, and the login's windows as
/// reported at the start.
fn daemon_reporting(windows: Vec<UsageWindow>) -> DaemonState {
    let base = daemon_on_login(8, &[], true, Some((LOGIN, 8)));
    let mut d = base;
    let next = d.seq().map_or(1, |s| s.0 + 1);
    let report = Envelope {
        seq: Seq(next),
        at: START,
        by: Actor::Daemon,
        event: DaemonEvent::UsageReported {
            account: account(),
            windows,
            limit: None,
            backoff: None,
        },
    };
    d.apply(&report).expect("the report folds");
    d
}

/// The CEO, a lead and a worker under it, each with a task, and only the cheap harness allowed
/// unless `dear` is.
struct Team {
    p: Project,
    worker_task: TaskId,
}

fn team(dear: bool) -> Team {
    let mut allowed = vec![CHEAP];
    if dear {
        allowed.push(DEAR);
    }
    let mut p = Project::new(
        &allowed,
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.b.push(
        Actor::Agent(p.lead),
        ProjectEvent::AgentAdded(Agent {
            id: WORKER,
            role: "Dev".into(),
            charter: "c".into(),
            position: Position::Worker {
                parent: p.lead,
                effort: None,
                manager: false,
                budget: None,
            },
            appearance: Default::default(),
            max_concurrency: 1,
        }),
    );
    p.task(Effort::Low);
    let worker_task =
        p.b.open_delegated(Party::Agent(p.lead), WORKER, "w", "a", Effort::Low);
    Team { p, worker_task }
}

fn need(agent: AgentId) -> Need {
    Need {
        agent,
        task: None,
        purpose: Purpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        model: None,
        effort: None,
        advisory_effort: None,
    }
}

fn decide(
    daemon: &DaemonState,
    t: &Team,
    need: &Need,
    room: Option<Room>,
    now: Timestamp,
) -> Result<Decision, Vec<Incompatible>> {
    let installed = installed();
    let occupancy = occupied(0, None);
    let mut w = world(daemon, t.p.state(), &installed, &occupancy, now);
    w.room = room;
    // The dear harness is installed but, in most of these, not allowed, which every refusal says.
    choose(&w, need).map_err(|why| {
        why.into_iter()
            .filter(|i| *i != Incompatible::NothingAllowed)
            .collect()
    })
}

fn started(d: Result<Decision, Vec<Incompatible>>) -> Choice {
    match d {
        Ok(Decision::Start { choice, .. }) => choice,
        other => panic!("expected a start, got {other:?}"),
    }
}

#[test]
fn a_window_past_where_new_work_stops_queues_a_new_worker_until_it_resets() {
    let d = daemon_reporting(vec![
        window("5-hour", 96, Some(2 * HOUR)),
        window("7-day", 40, Some(90 * HOUR)),
    ]);
    let t = team(false);
    let why = decide(&d, &t, &need(WORKER), None, START).unwrap_err();
    assert_eq!(
        why,
        vec![Incompatible::Allowance {
            account: account(),
            window: "5-hour".into(),
            used: Percent::new(96).unwrap(),
            stops_at: Percent::new(90).unwrap(),
            resets_at: Some(START + 2 * HOUR),
        }]
    );
    assert_eq!(
        DriverWait::of(&why),
        DriverWait::Queued {
            expected: Some(START + 2 * HOUR)
        }
    );
    // Once the reset time has passed, the window holds nothing back, job or no job.
    let after = started(decide(&d, &t, &need(WORKER), None, START + 2 * HOUR));
    assert_eq!(after.harness, CHEAP);
}

/// The objective's round ends while a worker is queued for a window. Rules are checked in order,
/// so the window is what it waits for while the window is spent, and the round's end once the
/// window has reset.
#[test]
fn a_worker_queued_for_a_window_when_the_round_ends_waits_for_the_window_then_for_the_round() {
    let d = daemon_reporting(vec![window("5-hour", 96, Some(2 * HOUR))]);
    let mut t = team(false);
    t.p.b.push(
        Actor::Builder,
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    t.p.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: Objective {
                command: "cat score".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(1),
                round_time: None,
                network: false,
            },
            hidden: "/data/p/objective".into(),
        },
    );
    t.p.b.push(
        Actor::Daemon,
        ProjectEvent::RoundOpened(Round {
            number: RoundNo(1),
            budget: Money::from_dollars(1),
            time: None,
        }),
    );
    let why = decide(&d, &t, &need(WORKER), None, START).unwrap_err();
    assert!(
        matches!(why.as_slice(), [Incompatible::Allowance { .. }]),
        "{why:?}"
    );
    t.p.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round: RoundNo(1),
            event: RoundEvent::Ended(RoundEnd::Time),
        },
    );
    let why = decide(&d, &t, &need(WORKER), None, START).unwrap_err();
    assert!(
        matches!(why.as_slice(), [Incompatible::Allowance { .. }]),
        "{why:?}"
    );
    assert_eq!(
        DriverWait::of(&why),
        DriverWait::Queued {
            expected: Some(START + 2 * HOUR)
        }
    );
    assert_eq!(
        decide(&d, &t, &need(WORKER), None, START + 2 * HOUR).unwrap_err(),
        vec![Incompatible::RoundOver(RoundNo(1))]
    );
}

#[test]
fn the_reserve_above_it_is_for_the_chief_the_leads_and_work_in_flight() {
    let t = team(false);
    let at = |used| daemon_reporting(vec![window("5-hour", used, Some(HOUR))]);
    // At 96 the lead and the chief still start; at 97 they wait.
    started(decide(&at(96), &t, &need(t.p.lead), None, START));
    started(decide(&at(96), &t, &need(t.p.ceo), None, START));
    assert!(matches!(
        decide(&at(97), &t, &need(t.p.lead), None, START).unwrap_err()[..],
        [Incompatible::Allowance { stops_at, .. }] if stops_at.value() == 97
    ));
    // A worker whose task is begun goes on until the window is spent.
    let mut t = t;
    t.p.b.push(
        Actor::Agent(WORKER),
        ProjectEvent::Task {
            task: t.worker_task,
            event: TaskEvent::ProgressNoted(Progress {
                note: "half".into(),
                done: None,
            }),
        },
    );
    started(decide(&at(99), &t, &need(WORKER), None, START));
    assert!(matches!(
        decide(&at(100), &t, &need(WORKER), None, START).unwrap_err()[..],
        [Incompatible::Allowance { stops_at, .. }] if stops_at == Percent::ALL
    ));
    // So does one whose last driver ended mid-task, as the turn loop says.
    let fresh = team(false);
    let resuming = Need {
        in_flight: true,
        ..need(WORKER)
    };
    started(decide(&at(99), &fresh, &resuming, None, START));
}

#[test]
fn a_spent_login_hands_the_work_to_another_allowed_harness() {
    let d = daemon_reporting(vec![window("5-hour", 100, Some(3 * HOUR))]);
    let t = team(true);
    let choice = started(decide(&d, &t, &need(WORKER), None, START));
    assert_eq!(choice.harness, DEAR, "the dear harness runs on a key");
}

#[test]
fn the_machine_floors_refuse_a_new_driver_until_there_is_room() {
    let d = daemon_reporting(vec![]);
    let t = team(false);
    let room = |memory_gib, disk_gib| Room {
        memory_free: ByteCount::gib(memory_gib),
        memory_total: ByteCount::gib(32),
        disk_free: ByteCount::gib(disk_gib),
        disk_total: ByteCount::gib(1000),
    };
    let settings = d.settings();
    assert_eq!(
        decide(&d, &t, &need(WORKER), Some(room(1, 500)), START).unwrap_err(),
        vec![Incompatible::MemoryLow {
            free: ByteCount::gib(1),
            floor: settings.memory_floor,
        }]
    );
    assert_eq!(
        decide(&d, &t, &need(WORKER), Some(room(16, 5)), START).unwrap_err(),
        vec![Incompatible::DiskLow {
            free: ByteCount::gib(5),
            floor: settings.disk_floor,
        }]
    );
    started(decide(&d, &t, &need(WORKER), Some(room(16, 500)), START));
    // A machine that could not be measured is refused nothing.
    started(decide(&d, &t, &need(WORKER), None, START));
}

/// R12: with a build room set, each live driver of the project may be building, so a new one
/// needs the floor and that room again for itself and for each of them.
#[test]
fn a_project_with_a_build_room_keeps_that_much_disk_for_each_live_driver_and_the_new_one() {
    let d = daemon_reporting(vec![]);
    let mut t = team(false);
    let disk = |gib| Room {
        memory_free: ByteCount::gib(16),
        memory_total: ByteCount::gib(32),
        disk_free: ByteCount::gib(gib),
        disk_total: ByteCount::gib(1000),
    };
    // Without one, the floor alone: 60 GB is enough.
    started(decide(&d, &t, &need(WORKER), Some(disk(60)), START));
    t.p.b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(x100_core::project::SettingChange::Sandbox(
            x100_core::sandbox::SandboxSetup {
                build_room: Some(ByteCount::gib(40)),
                ..Default::default()
            },
        )),
    );
    let floor = d.settings().disk_floor;
    assert_eq!(floor, ByteCount::gib(50));
    started(decide(&d, &t, &need(WORKER), Some(disk(90)), START));
    let (ceo, lead) = (t.p.ceo, t.p.lead);
    for agent in [ceo, lead] {
        t.p.b.start_driver(
            agent,
            small(),
            Effort::Low,
            x100_core::driver::StartReason::Wake,
        );
    }
    // Two live drivers and this one: 50 + 3 x 40 = 170 GB.
    assert_eq!(
        decide(&d, &t, &need(WORKER), Some(disk(169)), START).unwrap_err(),
        vec![Incompatible::BuildRoom {
            free: ByteCount::gib(169),
            needed: ByteCount::gib(170),
            builds: 3,
        }]
    );
    started(decide(&d, &t, &need(WORKER), Some(disk(170)), START));
}

#[test]
fn the_queue_goes_in_flight_first_then_by_place_then_by_mark() {
    let mut t = team(false);
    let worker = |t: &Team| rank(t.p.state(), &need(WORKER));
    let lead = rank(t.p.state(), &need(t.p.lead));
    let chief = rank(t.p.state(), &need(t.p.ceo));
    assert!(chief > lead && lead > worker(&t));
    let lab = rank(
        t.p.state(),
        &Need {
            purpose: Purpose::Lab {
                trial: TrialId::from_u128(1),
                arm: Arm::Changed,
                run: 1,
            },
            ..need(WORKER)
        },
    );
    assert!(worker(&t) > lab, "project work before the lab's");
    let normal = worker(&t);
    t.p.b.push(
        Actor::Agent(t.p.lead),
        ProjectEvent::Task {
            task: t.worker_task,
            event: TaskEvent::PrioritySet(Priority::Urgent),
        },
    );
    assert!(worker(&t) > normal, "urgent before normal");
    assert!(chief > worker(&t), "a mark orders within a place");
    let resuming = rank(
        t.p.state(),
        &Need {
            in_flight: true,
            ..need(WORKER)
        },
    );
    assert_eq!(
        resuming,
        Rank {
            in_flight: true,
            role: Role::Worker,
            priority: Priority::Urgent,
            work: true,
        }
    );
    assert!(resuming > chief, "work in flight before anything new");
}

fn apply(d: &mut DaemonState, at: Timestamp, events: Vec<(Actor, DaemonEvent)>) {
    for (by, event) in events {
        let seq = Seq(d.seq().map_or(1, |s| s.0 + 1));
        d.apply(&Envelope { seq, at, by, event })
            .expect("the events fold");
    }
}

fn scheduled_resets(d: &DaemonState) -> Vec<Timestamp> {
    d.jobs()
        .filter(|j| matches!(j.job.does, DaemonJob::ResetWindow { .. }))
        .filter_map(|j| match j.state {
            x100_core::job::JobState::Scheduled { due, .. } => Some(due),
            _ => None,
        })
        .collect()
}

#[test]
fn a_report_is_recorded_when_it_says_something_new_and_a_full_window_gets_its_reset() {
    let mut d = daemon_reporting(vec![]);
    let mut n = 0;
    let mut job = || {
        n += 1;
        JobId::from_u128(500 + n)
    };
    let first = heard(
        &d,
        &account(),
        vec![
            window("5-hour", 92, Some(HOUR)),
            window("7-day", 30, Some(90 * HOUR)),
        ],
        None,
        None,
        START,
        &mut job,
    );
    apply(&mut d, START, first);
    assert_eq!(d.windows(&account()).len(), 2);
    // Only the window that holds work back gets a reset job.
    assert_eq!(scheduled_resets(&d), vec![START + HOUR]);
    let same = || vec![window("5-hour", 92, Some(HOUR))];
    assert!(
        heard(
            &d,
            &account(),
            same(),
            None,
            None,
            START + Duration::from_secs(60),
            &mut job
        )
        .is_empty()
    );
    let later = START + x100_router::REHEAR;
    let again = heard(&d, &account(), same(), None, None, later, &mut job);
    assert_eq!(
        again.len(),
        1,
        "heard again after a while, with no second job"
    );
    // The reset moved: the old job is called off and a new one scheduled.
    let moved = heard(
        &d,
        &account(),
        vec![window("5-hour", 93, Some(2 * HOUR))],
        None,
        None,
        START,
        &mut job,
    );
    apply(&mut d, START, moved);
    assert_eq!(scheduled_resets(&d), vec![START + 2 * HOUR]);
    let freed = heard(
        &d,
        &account(),
        vec![window("5-hour", 5, Some(2 * HOUR))],
        None,
        None,
        later,
        &mut job,
    );
    apply(&mut d, later, freed);
    assert!(
        scheduled_resets(&d).is_empty(),
        "no second wake is due for the released hold"
    );
}

#[test]
fn a_limit_spends_the_window_until_the_time_it_names_or_a_fallback() {
    let d = daemon_reporting(vec![
        window("5-hour", 97, Some(2 * HOUR)),
        window("7-day", 60, Some(90 * HOUR)),
    ]);
    let named = spent(
        &d,
        &account(),
        &small().model,
        Some("7-day".into()),
        Some(START + 80 * HOUR),
        START,
    );
    assert_eq!(named, (window("7-day", 100, Some(80 * HOUR)), None));
    // Words that name no window: the fullest one that resets later is taken to be it.
    let unnamed = spent(&d, &account(), &small().model, None, None, START);
    assert_eq!(unnamed, (window("5-hour", 100, Some(2 * HOUR)), None));
    // Nothing known at all: held for the account's first backoff.
    let bare = daemon_reporting(vec![]);
    let (fallback, backoff) = spent(&bare, &account(), &small().model, None, None, START);
    assert_eq!(fallback.name, "limit");
    assert_eq!(fallback.resets_at, Some(START + x100_router::FIRST_HOLD));
    assert_eq!(backoff.map(|b| b.count), Some(1));
}

/// The owner, on a Gemini key's 429 (`RESOURCE_EXHAUSTED`, which names no reset): about two
/// minutes after a first one, doubling on each repeat up to an hour, and back to two minutes once
/// a turn completes on the account. Each hold is recorded with the limit, so the next one reads
/// the count from the log.
#[test]
fn a_limit_with_no_reset_backs_off_from_two_minutes_doubling_to_the_fallback_until_a_turn_completes()
 {
    let mut d = daemon_reporting(vec![]);
    let cap = d.settings().limit_fallback;
    assert_eq!(
        cap, HOUR,
        "the default fallback is the hour the owner named"
    );
    let mut now = START;
    let mut n = 0;
    let mut hold = || {
        let (window, backoff) = spent(&d, &account(), &small().model, None, None, now);
        n += 1;
        let events = heard(
            &d,
            &account(),
            vec![window.clone()],
            Some("RESOURCE_EXHAUSTED".into()),
            backoff,
            now,
            || JobId::from_u128(900 + n),
        );
        apply(&mut d, now, events);
        let backoff = backoff.expect("no reset was given");
        assert_eq!(window.resets_at, Some(now + backoff.lasts));
        assert_eq!(
            d.backoff(&account()),
            Some(backoff),
            "recorded with the limit"
        );
        now = now + backoff.lasts + Duration::from_secs(1);
        (backoff.count, backoff.lasts.as_secs() / 60)
    };
    let holds: Vec<_> = (0..8).map(|_| hold()).collect();
    assert_eq!(
        holds,
        vec![
            (1, 2),
            (2, 4),
            (3, 8),
            (4, 16),
            (5, 32),
            (6, 60),
            (7, 60),
            (8, 60)
        ]
    );
    // A completed turn on the account starts it again from two minutes.
    let reset = x100_router::turn_completed(&d, &account()).expect("it had a backoff");
    apply(&mut d, now, vec![(Actor::Daemon, reset)]);
    assert_eq!(d.backoff(&account()), None);
    assert_eq!(
        x100_router::turn_completed(&d, &account()),
        None,
        "nothing to reset"
    );
    let (_, after) = spent(&d, &account(), &small().model, None, None, now);
    assert_eq!(
        after.map(|b| (b.count, b.lasts)),
        Some((1, x100_router::FIRST_HOLD))
    );
}

#[test]
fn a_reset_job_records_the_reset_only_once_its_time_has_come() {
    let d = daemon_reporting(vec![window("5-hour", 100, Some(HOUR))]);
    let job = Job {
        id: JobId::from_u128(9),
        when: Schedule::Once { at: START + HOUR },
        does: DaemonJob::ResetWindow {
            account: account(),
            window: "5-hour".into(),
        },
    };
    assert_eq!(window_reset(&d, &job, START), None);
    let reset = window_reset(&d, &job, START + HOUR).expect("the reset");
    let mut d = d;
    apply(&mut d, START + HOUR, vec![(Actor::Daemon, reset)]);
    let w = &d.windows(&account())[0];
    assert_eq!(w.window.used, Percent::ZERO);
    assert_eq!(w.limit, None);
}

#[test]
fn a_full_window_with_no_reset_time_clears_the_fallback_after_it_was_heard() {
    let d = daemon_reporting(vec![window("5-hour", 95, None)]);
    let fallback = d.settings().limit_fallback;
    let t = team(false);
    let why = decide(&d, &t, &need(WORKER), None, START).unwrap_err();
    assert!(
        matches!(&why[..], [Incompatible::Allowance { resets_at: Some(at), .. }] if *at == START + fallback),
        "{why:?}"
    );
    started(decide(&d, &t, &need(WORKER), None, START + fallback));
    // Its report schedules the job that clears it then, and the job records it.
    let mut fresh = daemon_reporting(vec![]);
    let events = heard(
        &fresh,
        &account(),
        vec![window("5-hour", 95, None)],
        None,
        None,
        START,
        || JobId::from_u128(77),
    );
    apply(&mut fresh, START, events);
    assert_eq!(scheduled_resets(&fresh), vec![START + fallback]);
    let job = fresh
        .jobs()
        .find(|j| j.job.id == JobId::from_u128(77))
        .unwrap()
        .job
        .clone();
    assert_eq!(
        window_reset(&fresh, &job, START + fallback - HOUR / 2),
        None
    );
    let reset = window_reset(&fresh, &job, START + fallback).expect("cleared");
    apply(&mut fresh, START + fallback, vec![(Actor::Daemon, reset)]);
    assert_eq!(fresh.windows(&account())[0].window.used, Percent::ZERO);
}

/// R2's reflection is the chief's work like any other in R9's queue: a chief that holds only a
/// reflection ranks as the chief at normal priority, starts below the chief's share of a window
/// and waits above it, and starts no turn while an ended round waits for its score.
#[test]
fn a_reflection_held_alone_queues_as_the_chiefs_work_and_waits_out_a_rounds_end() {
    let mut p = Project::new(
        &[CHEAP],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    let task =
        p.b.open_delegated(Party::Builder, p.ceo, "Reflect", "Reflect.", Effort::Medium);
    p.b.push(
        Actor::Daemon,
        ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
            task,
            trigger: x100_core::signal::Trigger::Schedule,
        }),
    );
    let chief = need(p.ceo);
    assert_eq!(
        rank(p.state(), &chief),
        Rank {
            in_flight: false,
            role: Role::Chief,
            priority: Priority::Normal,
            work: true,
        }
    );
    let installed = installed();
    let occupancy = occupied(0, None);
    let decide = |p: &Project, used| {
        let d = daemon_reporting(vec![window("5-hour", used, Some(HOUR))]);
        choose(&world(&d, p.state(), &installed, &occupancy, START), &chief).map_err(|why| {
            why.into_iter()
                .filter(|i| *i != Incompatible::NothingAllowed)
                .collect::<Vec<_>>()
        })
    };
    started(decide(&p, 96));
    let why = decide(&p, 97).unwrap_err();
    assert!(
        matches!(why[..], [Incompatible::Allowance { stops_at, .. }] if stops_at.value() == 97),
        "{why:?}"
    );
    assert_eq!(
        DriverWait::of(&why),
        DriverWait::Queued {
            expected: Some(START + HOUR)
        }
    );

    p.b.push(
        Actor::Builder,
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    p.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: Objective {
                command: "cat score".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(1),
                round_time: None,
                network: false,
            },
            hidden: "/data/p/objective".into(),
        },
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::RoundOpened(Round {
            number: RoundNo(1),
            budget: Money::from_dollars(1),
            time: None,
        }),
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round: RoundNo(1),
            event: RoundEvent::Ended(RoundEnd::Time),
        },
    );
    assert_eq!(
        decide(&p, 10).unwrap_err(),
        vec![Incompatible::RoundOver(RoundNo(1))],
        "no turn between a round's end and its score"
    );
}

#[test]
fn a_changed_model_scope_is_news_even_at_the_same_usage_and_reset() {
    let old = window("quota", 98, Some(HOUR));
    let d = daemon_reporting(vec![old.clone()]);
    let mut changed = old;
    changed.models = Some([small().model].into());
    let events = heard(&d, &account(), vec![changed], None, None, START, || {
        JobId::from_u128(100)
    });
    assert!(
        events
            .iter()
            .any(|(_, event)| matches!(event, DaemonEvent::UsageReported { .. }))
    );
}

#[test]
fn a_spent_scoped_window_stays_on_its_models_and_other_limits_do_not_borrow_it() {
    let mut scoped = window("third-party", 95, Some(HOUR));
    scoped.models = Some([small().model].into());
    let d = daemon_reporting(vec![scoped.clone()]);
    let (matched, _) = spent(&d, &account(), &small().model, None, None, START);
    assert_eq!(matched.models, scoped.models);
    let (other, retry) = spent(&d, &account(), &mid().model, None, None, START);
    assert_eq!(other.name, "limit");
    assert!(retry.is_some());
}

#[test]
fn a_reset_allows_a_retry_without_supplying_a_fresh_headroom_reading() {
    let mut d = daemon_reporting(vec![window("daily", 100, Some(HOUR))]);
    let model = small().model;
    let installed = installed();
    let health = x100_router::availability(&d, &installed, CHEAP, &model, START);
    let held = health.limiting_window(Percent::ALL).unwrap();
    assert!(health.fresh(held));
    let stale = x100_router::availability(&d, &installed, CHEAP, &model, START + HOUR / 2);
    assert!(!stale.fresh(stale.limiting_window(Percent::ALL).unwrap()));
    d.apply(&Envelope {
        seq: Seq(d.seq().unwrap().0 + 1),
        at: START + HOUR,
        by: Actor::Daemon,
        event: DaemonEvent::WindowReset {
            account: account(),
            window: "daily".into(),
        },
    })
    .unwrap();
    let health = x100_router::availability(&d, &installed, CHEAP, &model, START + HOUR);
    assert!(health.limiting_window(Percent::ALL).is_none());
    assert!(!health.fresh(health.windows().next().unwrap()));
}
