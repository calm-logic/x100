mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::Agent;
use x100_core::capacity::{Account, ByteCount, Priority, Room, UsageWindow};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::DaemonState;
use x100_core::harness::Login;
use x100_core::id::{AgentId, JobId, TaskId};
use x100_core::job::{DaemonJob, Job, Schedule};
use x100_core::money::{Money, Percent};
use x100_core::objective::{Direction, Objective, Round, RoundEnd, RoundEvent, RoundNo};
use x100_core::party::{Actor, Party};
use x100_core::run::{Incompatible, RoomWait, RunPurpose};
use x100_core::task::{Progress, TaskEvent};
use x100_core::testing::START;
use x100_core::time::Timestamp;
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

struct Team {
    p: Project,
    worker_task: TaskId,
}

fn team(dear: bool) -> Team {
    let mut allowed = vec![CHEAP];
    if dear {
        allowed.push(DEAR);
    }
    let mut p = Project::new(&allowed, EffortRange::FULL, Money::from_dollars(50));
    p.b.push(
        Actor::Agent(p.tech),
        ProjectEvent::AgentAdded(Agent {
            id: WORKER,
            name: "Dev".into(),
        }),
    );
    let tech_task = p.task(Effort::Low);
    let worker_task =
        p.b.open_delegated(Party::Agent(p.tech), WORKER, "w", "a", Effort::Low);
    let tech_run = p.open_run(p.tech, tech_task, None);
    p.open_run(WORKER, worker_task, Some(tech_run));
    Team { p, worker_task }
}

fn need(agent: AgentId) -> Need {
    Need {
        agent,
        task: None,
        purpose: RunPurpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        pick: Default::default(),
        advisory_effort: None,
        wider_than: None,
        resumes: None,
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
fn a_window_past_where_new_work_stops_queues_a_new_agent_until_it_resets() {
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
        RoomWait::of(&why),
        RoomWait::Queued {
            expected: Some(START + 2 * HOUR)
        }
    );
    let after = started(decide(&d, &t, &need(WORKER), None, START + 2 * HOUR));
    assert_eq!(after.harness, CHEAP);
}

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
        RoomWait::of(&why),
        RoomWait::Queued {
            expected: Some(START + 2 * HOUR)
        }
    );
    assert_eq!(
        decide(&d, &t, &need(WORKER), None, START + 2 * HOUR).unwrap_err(),
        vec![Incompatible::RoundOver(RoundNo(1))]
    );
}

#[test]
fn an_agent_joins_the_reserve_once_its_run_has_delegated_even_after_the_child_ends() {
    let at = |used| daemon_reporting(vec![window("5-hour", used, Some(HOUR))]);
    let mut p = Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50));
    p.b.push(
        Actor::Agent(p.tech),
        ProjectEvent::AgentAdded(Agent {
            id: WORKER,
            name: "Dev".into(),
        }),
    );
    let tech_task = p.task(Effort::Low);
    let tech_run = p.open_run(p.tech, tech_task, None);
    let t = Team {
        p,
        worker_task: tech_task,
    };
    let leaf = decide(&at(96), &t, &need(t.p.tech), None, START).unwrap_err();
    assert!(
        matches!(leaf[..], [Incompatible::Allowance { stops_at, .. }] if stops_at.value() == 90),
        "{leaf:?}"
    );
    let mut t = t;
    let worker_task =
        t.p.b
            .open_delegated(Party::Agent(t.p.tech), WORKER, "w", "a", Effort::Low);
    t.p.open_run(WORKER, worker_task, Some(tech_run));
    t.p.b.push(
        Actor::Agent(t.p.tech),
        ProjectEvent::Task {
            task: worker_task,
            event: TaskEvent::Cancelled {
                reason: "Not needed.".into(),
            },
        },
    );
    started(decide(&at(96), &t, &need(t.p.tech), None, START));
}

#[test]
fn the_reserve_above_it_is_for_the_lead_agents_that_delegated_and_work_in_flight() {
    let t = team(false);
    let at = |used| daemon_reporting(vec![window("5-hour", used, Some(HOUR))]);
    started(decide(&at(96), &t, &need(t.p.tech), None, START));
    started(decide(&at(96), &t, &need(t.p.lead), None, START));
    assert!(matches!(
        decide(&at(97), &t, &need(t.p.tech), None, START).unwrap_err()[..],
        [Incompatible::Allowance { stops_at, .. }] if stops_at.value() == 97
    ));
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
fn the_machine_floors_refuse_a_new_connection_until_there_is_room() {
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
    started(decide(&d, &t, &need(WORKER), None, START));
}

#[test]
fn a_project_with_a_build_room_keeps_that_much_disk_for_each_live_connection_and_the_new_one() {
    let d = daemon_reporting(vec![]);
    let mut t = team(false);
    let disk = |gib| Room {
        memory_free: ByteCount::gib(16),
        memory_total: ByteCount::gib(32),
        disk_free: ByteCount::gib(gib),
        disk_total: ByteCount::gib(1000),
    };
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
    let (lead, tech) = (t.p.lead, t.p.tech);
    for agent in [lead, tech] {
        t.p.b.grant_lease(
            agent,
            small(),
            Effort::Low,
            x100_core::run::LeaseStart::Wake,
        );
    }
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
    let tech = rank(t.p.state(), &need(t.p.tech));
    let project_lead = rank(t.p.state(), &need(t.p.lead));
    assert!(project_lead > tech && tech > worker(&t));
    let normal = worker(&t);
    t.p.b.push(
        Actor::Agent(t.p.tech),
        ProjectEvent::Task {
            task: t.worker_task,
            event: TaskEvent::PrioritySet(Priority::Urgent),
        },
    );
    assert!(worker(&t) > normal, "urgent before normal");
    assert!(project_lead > worker(&t), "a mark orders within a place");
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
            role: Role::Leaf,
            priority: Priority::Urgent,
        }
    );
    assert!(
        resuming > project_lead,
        "work in flight before anything new"
    );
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
        Some("7-day".into()),
        Some(START + 80 * HOUR),
        START,
    );
    assert_eq!(named, (window("7-day", 100, Some(80 * HOUR)), None));
    let unnamed = spent(&d, &account(), None, None, START);
    assert_eq!(unnamed, (window("5-hour", 100, Some(2 * HOUR)), None));
    let bare = daemon_reporting(vec![]);
    let (fallback, backoff) = spent(&bare, &account(), None, None, START);
    assert_eq!(fallback.name, "limit");
    assert_eq!(fallback.resets_at, Some(START + x100_router::FIRST_HOLD));
    assert_eq!(backoff.map(|b| b.count), Some(1));
}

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
        let (window, backoff) = spent(&d, &account(), None, None, now);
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
    let reset = x100_router::turn_completed(&d, &account()).expect("it had a backoff");
    apply(&mut d, now, vec![(Actor::Daemon, reset)]);
    assert_eq!(d.backoff(&account()), None);
    assert_eq!(
        x100_router::turn_completed(&d, &account()),
        None,
        "nothing to reset"
    );
    let (_, after) = spent(&d, &account(), None, None, now);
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

#[test]
fn a_reflection_held_alone_queues_as_the_leads_work_and_waits_out_a_rounds_end() {
    let mut p = Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50));
    let task = p.b.open_delegated(
        Party::Builder,
        p.lead,
        "Reflect",
        "Reflect.",
        Effort::Medium,
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
            task,
            trigger: x100_core::signal::Trigger::Schedule,
        }),
    );
    let project_lead = need(p.lead);
    assert_eq!(
        rank(p.state(), &project_lead),
        Rank {
            in_flight: false,
            role: Role::Lead,
            priority: Priority::Normal,
        }
    );
    let installed = installed();
    let occupancy = occupied(0, None);
    let decide = |p: &Project, used| {
        let d = daemon_reporting(vec![window("5-hour", used, Some(HOUR))]);
        choose(
            &world(&d, p.state(), &installed, &occupancy, START),
            &project_lead,
        )
        .map_err(|why| {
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
        RoomWait::of(&why),
        RoomWait::Queued {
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
fn the_builder_releases_a_wrong_hold_and_the_next_report_restores_the_real_reading() {
    use x100_router::{NotHeld, release};
    let mut d = daemon_reporting(vec![window("7-day", 70, Some(90 * HOUR))]);
    let mut n = 0;
    let mut job = || {
        n += 1;
        JobId::from_u128(900 + n)
    };
    let said = "Waiting for connection: Login 7-day usage limit 100%, resets Dec 1, 1am";
    let (spent_window, backoff) = spent(&d, &account(), None, None, START);
    let held = heard(
        &d,
        &account(),
        vec![spent_window],
        Some(said.into()),
        backoff,
        START,
        &mut job,
    );
    apply(&mut d, START, held);
    assert_eq!(d.windows(&account())[0].window.used, Percent::ALL);

    let (event, released) = release(&d, &account(), "7-day", START).expect("it holds work back");
    assert_eq!(released.used, Percent::ALL);
    assert_eq!(released.resets_at, Some(START + 90 * HOUR));
    assert_eq!(released.limit.as_deref(), Some(said));
    apply(&mut d, START, vec![(Actor::Builder, event)]);
    let left = &d.windows(&account())[0];
    assert_eq!(
        (
            left.window.used,
            left.window.resets_at,
            left.limit.as_deref()
        ),
        (Percent::ZERO, None, None)
    );
    assert_eq!(release(&d, &account(), "7-day", START), Err(NotHeld::Free));
    assert_eq!(
        release(&d, &account(), "5-hour", START),
        Err(NotHeld::Unknown)
    );
    let later = START + Duration::from_secs(60);
    let real = heard(
        &d,
        &account(),
        vec![window("7-day", 70, Some(90 * HOUR))],
        None,
        None,
        later,
        &mut job,
    );
    assert!(
        real.iter()
            .any(|(_, e)| matches!(e, DaemonEvent::UsageReported { .. })),
        "{real:?}"
    );
    apply(&mut d, later, real);
    assert_eq!(d.windows(&account())[0].window.used.value(), 70);
}
