//! Capacity in the orchestrator: a turn that stops on a subscription's usage limit spends its
//! login until the time the words name and hands the work to another allowed harness, or queues it
//! until then, with no retry; and the machine's floors of free memory and disk hold a driver back
//! until there is room.

mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::{Account, ByteCount, Room};
use x100_core::driver::{DriverState, DriverWait, Failure, Incompatible};
use x100_core::event::ProjectEvent;
use x100_core::fold::{DriverRecord, Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::{Login, ProviderFailure};
use x100_core::id::AgentId;
use x100_core::job::{DaemonJob, JobState};
use x100_core::settings::DaemonSettings;
use x100_core::task::{TaskEvent, TaskState};

const LOGIN: &str = "/home/builder/.claude";
const FIVE_HOUR: &str = "You've hit your 5-hour limit \u{b7} resets 11pm";
const WEEKLY: &str = "You've hit your weekly limit \u{b7} resets Nov 16, 11pm";

/// The chief forms a lead, Dev, and hands it the builder's work. On the subscription harness a
/// first driver of Dev stops on `limit`; a driver that takes over from it, on either harness,
/// finishes the task.
fn subscription(limit: &str) -> String {
    format!(
        r#"
[harness]
name = "fake-subscription"

[[model]]
model = "sub"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "previous driver", input_contains = "Task: " }}
repeat = true
steps = [{{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Done after the reset." }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ text = "Working." }}, {{ fail = "usage_limit", detail = "{limit}" }}]
{TURNS}"#
    )
}

const KEY: &str = r#"
[harness]
name = "fake-key"

[[model]]
model = "key"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 5.0, output = 25.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n" }
repeat = true
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done on a key." } } }]
"#;

const TURNS: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "As named.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Handed to Dev.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Dev did it." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

fn account() -> Account {
    Account::Login(Login(LOGIN.into()))
}

async fn world(limit: &str, key_allowed: bool) -> World {
    let script = subscription(limit);
    let key = format!("{KEY}{TURNS}");
    let providers = [key.as_str()];
    let mut setup = Setup::new(&script);
    setup.providers = &providers;
    setup.logins = &[(0, LOGIN)];
    let only_subscription = [0];
    if !key_allowed {
        setup.allowed = Some(&only_subscription);
    }
    World::new(setup).await
}

fn devs(s: &ProjectState) -> Vec<&DriverRecord> {
    let dev = s.agents().find(|a| a.role == "Dev").unwrap();
    dev.drivers.iter().filter_map(|d| s.driver(*d)).collect()
}

fn dev(s: &ProjectState) -> AgentId {
    s.agents().find(|a| a.role == "Dev").unwrap().id
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn spent_until(said: &str) -> x100_core::time::Timestamp {
    x100_drivers::limits::read_limit(said, START)
        .resets_at
        .expect("the words name a time")
}

/// What stopped three builders on one login at once on 2026-11-17, a 429 of type `rate_limit`.
const CHICAGO: &str = "You've hit your 5-hour limit \u{b7} resets 1:20pm (America/Chicago)";

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_in_claude_codes_words_spends_the_login_and_the_work_moves_to_a_key() {
    moves_to_a_key(FIVE_HOUR).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_naming_its_time_zone_spends_the_login_until_then_in_that_zone() {
    moves_to_a_key(CHICAGO).await;
}

async fn moves_to_a_key(limit: &str) {
    let w = world(limit, true).await;
    w.send("Start: limit-a").await;
    w.until("Dev's task is done", |s| done(s, "limit-a")).await;
    w.settle().await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(
        ds.len(),
        2,
        "one driver stopped on the limit, one took over"
    );
    assert_eq!(ds[0].driver.harness, w.harnesses[0]);
    assert!(matches!(
        &ds[0].state,
        DriverState::Failed(Failure::Error {
            provider: Some(ProviderFailure::UsageLimit { said, .. }),
            ..
        }) if said == limit
    ));
    assert_eq!(ds[1].driver.harness, w.harnesses[1], "the key took it");
    // The login is spent until 11pm in the machine's time zone, with a job to say when it resets,
    // and nothing cooled off: a limit is not an outage.
    let until = spent_until(limit);
    // The failure is recorded with that reset, so its Log line says until when.
    assert!(matches!(
        &ds[0].state,
        DriverState::Failed(Failure::Error {
            provider: Some(ProviderFailure::UsageLimit { resets_at: Some(at), .. }),
            ..
        }) if *at == until
    ));
    w.daemon.with_state(|d| {
        let windows = d.windows(&account());
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].window.name, "5-hour");
        assert_eq!(windows[0].window.used.value(), 100);
        assert_eq!(windows[0].window.resets_at, Some(until));
        assert_eq!(windows[0].limit.as_deref(), Some(limit));
        assert!(d.cool_offs().is_empty());
        assert!(
            d.jobs()
                .any(|j| matches!(&j.job.does, DaemonJob::ResetWindow { .. })
                    && matches!(j.state, JobState::Scheduled { due, .. } if due == until))
        );
    });
    // No retry loop: the subscription started no other driver for anyone after the limit.
    let failed_at = ds[0].started;
    let later_on_subscription = s
        .drivers()
        .filter(|d| d.driver.harness == w.harnesses[0] && d.started > failed_at)
        .count();
    assert_eq!(later_on_subscription, 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_else_allowed_the_work_waits_for_the_weekly_reset_and_then_finishes() {
    let w = world(WEEKLY, false).await;
    w.send("Start: limit-b").await;
    w.until("Dev waits for the reset", |s| {
        s.agents().any(|a| {
            a.role == "Dev" && matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
        })
    })
    .await;
    w.settle().await;
    let until = spent_until(WEEKLY);
    let s = w.state();
    let AgentState::Waiting(Waiting::ForDriver(why)) = &s.agent(dev(&s)).unwrap().state else {
        unreachable!()
    };
    assert!(
        why.iter().any(|i| matches!(i,
            Incompatible::Allowance { window, used, resets_at: Some(at), .. }
                if window == "7-day" && used.value() == 100 && *at == until)),
        "{why:?}"
    );
    assert_eq!(
        DriverWait::of(why),
        DriverWait::Queued {
            expected: Some(until)
        }
    );
    assert_eq!(devs(&s).len(), 1, "nothing retried before the reset");
    // A day passes: still nothing, and the wait's deadline is past the reset, not a day away.
    w.clock_to(START + Duration::from_secs(24 * 3600)).await;
    w.settle().await;
    assert_eq!(devs(&w.state()).len(), 1);
    assert!(!done(&w.state(), "limit-b"));
    w.clock_to(until).await;
    w.until("Dev's task is done", |s| done(s, "limit-b")).await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(ds.len(), 2);
    assert!(ds[1].started >= until);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_floors_hold_a_driver_back_while_free_space_looks_low_and_start_it_once_it_recovers() {
    let script = format!("{KEY}{TURNS}");
    let mut setup = Setup::new(&script);
    setup.settings = DaemonSettings {
        memory_floor: ByteCount::gib(3),
        disk_floor: ByteCount::gib(20),
        ..setup.settings
    };
    let w = World::new(setup).await;
    let room = |memory, disk| Room {
        memory_free: ByteCount::gib(memory),
        memory_total: ByteCount::gib(32),
        disk_free: ByteCount::gib(disk),
        disk_total: ByteCount::gib(1000),
    };
    *w.room.lock().unwrap() = Some(room(1, 500));
    w.send("Start: floors").await;
    let low_memory = |s: &ProjectState| {
        s.agent(s.project().unwrap().ceo).is_some_and(|a| {
            matches!(&a.state, AgentState::Waiting(Waiting::ForDriver(why))
                if why.contains(&Incompatible::MemoryLow { free: ByteCount::gib(1), floor: ByteCount::gib(3) }))
        })
    };
    w.until("the chief waits for memory", low_memory).await;
    assert!(w.state().drivers().next().is_none(), "no driver started");
    // Memory frees, but the disk is now short: the next try says so.
    *w.room.lock().unwrap() = Some(room(8, 5));
    w.until("the chief waits for disk", |s| {
        s.agent(s.project().unwrap().ceo).is_some_and(|a| {
            matches!(&a.state, AgentState::Waiting(Waiting::ForDriver(why))
                if why.contains(&Incompatible::DiskLow { free: ByteCount::gib(5), floor: ByteCount::gib(20) }))
        })
    })
    .await;
    assert!(w.state().drivers().next().is_none());
    *w.room.lock().unwrap() = Some(room(8, 500));
    w.until("the work is done", |s| done(s, "floors")).await;
    w.finish().await;
}

/// A turn queued on the disk floor is decided again on the loop's own beat once the disk frees,
/// with no driver ending and nothing else happening: seen live, a new project's chief stayed
/// queued for eleven minutes after the disk had room. Each measure of the room takes a few
/// milliseconds here, as on a real machine, so the loop's beat for build cleanup always came due
/// before a recheck made afresh each time round the loop, and the recheck never ran.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_queued_on_the_disk_floor_starts_on_the_next_recheck_once_the_disk_frees() {
    let script = format!("{KEY}{TURNS}");
    let mut setup = Setup::new(&script);
    setup.settings = DaemonSettings {
        disk_floor: ByteCount::gib(50),
        ..setup.settings
    };
    let w = World::new(setup).await;
    *w.room_takes.lock().unwrap() = Duration::from_millis(5);
    let room = |disk| Room {
        memory_free: ByteCount::gib(8),
        memory_total: ByteCount::gib(32),
        disk_free: ByteCount::gib(disk),
        disk_total: ByteCount::gib(1000),
    };
    *w.room.lock().unwrap() = Some(room(13));
    w.send("Start: floors").await;
    w.until("the chief waits for disk", |s| {
        s.agent(s.project().unwrap().ceo).is_some_and(|a| {
            matches!(&a.state, AgentState::Waiting(Waiting::ForDriver(why))
                if why.contains(&Incompatible::DiskLow { free: ByteCount::gib(13), floor: ByteCount::gib(50) }))
        })
    })
    .await;
    // Several beats pass on the floor, so the loop has settled into waiting.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.state().drivers().next().is_none(), "no driver started");
    *w.room.lock().unwrap() = Some(room(128));
    let freed = std::time::Instant::now();
    // The recheck is every 50 ms in these tests; a second is twenty of them, for a loaded machine.
    let limit = Duration::from_secs(1);
    while w.state().drivers().next().is_none() {
        assert!(
            freed.elapsed() < limit,
            "the chief's turn did not start within {limit:?} of the disk freeing\n{}",
            w.summary()
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    eprintln!(
        "the chief's driver started {:?} after the disk freed",
        freed.elapsed()
    );
    w.until("the work is done", |s| done(s, "floors")).await;
    w.finish().await;
}

/// Three failures in a row hold the chief: it asks for no driver until something new reaches it,
/// and word of its own turns failing is not new. Nothing here waits on the wall clock: the test waits for the third driver to have failed
/// and for the loop to have seen its task end, then sends something new, and reads in the log that
/// no driver started between the third failure and the new message.
#[tokio::test(flavor = "multi_thread")]
async fn a_chief_with_no_task_whose_drivers_fail_stops_after_three() {
    let script = r#"
[harness]
name = "fake-broken"

[[model]]
model = "broken"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Try once more." }
repeat = true
steps = [{ text = "Back." }]

[[turn]]
repeat = true
steps = [{ fail = "run", detail = "broken" }]
"#;
    let mut setup = Setup::new(script);
    setup.start = Start::New;
    let w = World::new(setup).await;
    w.say("hello").await;
    let ceo = w.ceo;
    let failed = move |s: &ProjectState| {
        let drivers = &s.agent(ceo).unwrap().drivers;
        drivers.len() == 3
            && drivers
                .iter()
                .all(|d| matches!(s.driver(*d).unwrap().state, DriverState::Failed(_)))
    };
    w.until("the third driver failed", failed).await;
    // The loop has seen the third driver's task end. Had it not held the chief, it would have started
    // a fourth before, and that task would still be running.
    w.drivers_done().await;
    assert_eq!(
        w.state().agent(ceo).unwrap().drivers.len(),
        3,
        "no fourth driver"
    );
    w.say("Try once more.").await;
    w.settle().await;
    let log = w.log();
    let third_failed = log
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                x100_core::event::ProjectEvent::Driver {
                    event: x100_core::driver::DriverEvent::Failed(_),
                    ..
                }
            )
        })
        .nth(2)
        .expect("three failures")
        .seq;
    let sent = log
        .iter()
        .filter(|e| matches!(&e.event, x100_core::event::ProjectEvent::MessageSent(_)))
        .filter(|e| e.by == x100_core::party::Actor::Builder)
        .map(|e| e.seq)
        .nth(1)
        .expect("the new message is in the log");
    let started_between: Vec<_> = log
        .iter()
        .filter(|e| e.seq > third_failed && e.seq < sent)
        .filter(|e| matches!(e.event, x100_core::event::ProjectEvent::DriverStarted(_)))
        .collect();
    assert!(
        started_between.is_empty(),
        "no fourth driver before something new: {started_between:?}"
    );
    let s = w.state();
    let drivers = &s.agent(ceo).unwrap().drivers;
    assert_eq!(drivers.len(), 4, "the new message brought one driver");
    assert!(s.driver(drivers[3]).unwrap().turns > 0);
    w.finish().await;
}

/// A login with a Claude model and a dearer Gemini one, like an Antigravity login. Dev's first
/// driver stops on `limit`; the driver that takes over finishes the task.
fn two_models_on_a_login(limit: &str) -> String {
    format!(
        r#"
[harness]
name = "fake-antigravity-login"

[[model]]
model = "claude-sonnet-5-5"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[model]]
model = "gemini-4-argon"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 2.0, output = 10.0 }}

[[turn]]
when = {{ start_pack_contains = "previous driver", input_contains = "Task: " }}
repeat = true
steps = [{{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Done after the limit." }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ fail = "usage_limit", detail = "{limit}" }}]
{TURNS}"#
    )
}

/// PRD-84: Antigravity's third-party quota, in its recorded words, spends the login's
/// non-Gemini models until the reset it names, read on the daemon's clock, and the work goes on
/// on the same login's Gemini model. The agent is not stopped and the task is not given up.
#[tokio::test(flavor = "multi_thread")]
async fn antigravitys_third_party_quota_moves_the_work_to_the_same_logins_gemini_model() {
    let recorded =
        include_str!("../../x100-drivers/fixtures/failures/antigravity-third-party-quota.txt");
    let said = recorded.lines().next().unwrap();
    let script = two_models_on_a_login(said);
    let key = format!("{KEY}{TURNS}");
    let providers = [key.as_str()];
    let mut setup = Setup::new(&script);
    setup.providers = &providers;
    setup.logins = &[(0, LOGIN)];
    let w = World::new(setup).await;
    w.send("Start: third-party").await;
    w.until("Dev's task is done", |s| done(s, "third-party"))
        .await;
    w.settle().await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(
        ds.len(),
        2,
        "{:?}",
        ds.iter().map(|d| &d.driver.model).collect::<Vec<_>>()
    );
    assert_eq!(ds[0].driver.harness, w.harnesses[0]);
    assert_eq!(ds[0].driver.model.0, "claude-sonnet-5-5");
    assert_eq!(ds[1].driver.harness, w.harnesses[0], "the same login");
    assert_eq!(ds[1].driver.model.0, "gemini-4-argon");
    let until = ds[0].ended.unwrap() + Duration::from_secs(126 * 3600 + 29 * 60 + 45);
    assert!(
        matches!(
            &ds[0].state,
            DriverState::Failed(Failure::Error {
                provider: Some(ProviderFailure::UsageLimit { resets_at: Some(at), .. }),
                ..
            }) if *at == until
        ),
        "{:?}",
        ds[0].state
    );
    w.daemon.with_state(|d| {
        let windows = d.windows(&account());
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].window.name, "third-party");
        assert_eq!(windows[0].window.resets_at, Some(until));
        let models: Vec<&str> = windows[0]
            .window
            .models
            .iter()
            .flatten()
            .map(|m| m.0.as_str())
            .collect();
        assert_eq!(models, ["claude-sonnet-5-5"]);
        assert!(d.cool_offs().is_empty());
    });
    // The build reads what it wrote: the stored report, read back from the daemon's log, comes
    // through serde unchanged, models and all.
    let stored = w.daemon.read_after(None, usize::MAX >> 1).unwrap();
    let report = stored
        .iter()
        .find(|e| {
            matches!(&e.event, x100_core::event::DaemonEvent::UsageReported { windows, .. }
            if windows.iter().any(|w| w.models.is_some()))
        })
        .expect("the third-party window is stored");
    let json = serde_json::to_string(report).unwrap();
    assert!(
        json.contains("\"models\":[\"claude-sonnet-5-5\"]"),
        "{json}"
    );
    let back: x100_core::event::Envelope<x100_core::event::DaemonEvent> =
        serde_json::from_str(&json).unwrap();
    assert_eq!(&back, report);
    w.finish().await;
}

/// T-011: a spent account in words that leave no model out spends every model on it, so the
/// work goes to another account, not to the next cheapest model on the same one.
#[tokio::test(flavor = "multi_thread")]
async fn a_spent_account_moves_the_work_off_every_model_on_it() {
    let shape =
        include_str!("../../x100-drivers/fixtures/failures/antigravity-resource-exhausted.txt");
    let script = two_models_on_a_login(shape.trim());
    let key = format!("{KEY}{TURNS}");
    let providers = [key.as_str()];
    let mut setup = Setup::new(&script);
    setup.providers = &providers;
    setup.logins = &[(0, LOGIN)];
    let w = World::new(setup).await;
    w.send("Start: spent").await;
    w.until("Dev's task is done", |s| done(s, "spent")).await;
    w.settle().await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0].driver.model.0, "claude-sonnet-5-5");
    assert_eq!(ds[1].driver.harness, w.harnesses[1], "another account");
    w.daemon.with_state(|d| {
        let windows = d.windows(&account());
        assert_eq!(windows[0].window.models, None);
        // No reset was given: held for the account's first backoff, on a login as on a key.
        assert_eq!(
            windows[0].window.resets_at,
            Some(ds[0].ended.unwrap() + x100_router::FIRST_HOLD)
        );
    });
    w.finish().await;
}

/// A Gemini key whose Dev turns all stop on Google's `RESOURCE_EXHAUSTED`, in the shape
/// Antigravity reports it, which names no reset. The chief's turns complete on the same key.
fn gemini_key() -> String {
    let shape =
        include_str!("../../x100-drivers/fixtures/failures/antigravity-resource-exhausted.txt");
    format!(
        r#"
[harness]
name = "fake-gemini-key"

[[model]]
model = "gemini-4-argon"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 2.0, output = 10.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ fail = "usage_limit", detail = "{}" }}]
{TURNS}"#,
        shape.trim()
    )
}

/// The hold the router gave a driver that stopped on a limit, and its backoff.
fn held(d: &DriverRecord) -> (x100_core::time::Timestamp, x100_core::capacity::Backoff) {
    match &d.state {
        DriverState::Failed(Failure::Error {
            provider:
                Some(ProviderFailure::UsageLimit {
                    resets_at: Some(at),
                    backoff: Some(b),
                    ..
                }),
            ..
        }) => (*at, *b),
        other => panic!("not a limit with a backoff: {other:?}"),
    }
}

async fn dev_held(w: &World, limits: usize) -> (x100_core::time::Timestamp, (u32, u64)) {
    w.until("Dev waits out the key's cool-off", move |s| {
        s.agents().any(|a| {
            a.role == "Dev"
                && a.drivers.len() == limits
                && matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(ds.len(), limits, "nothing retried during the cool-off");
    let last = ds[limits - 1];
    let (until, backoff) = held(last);
    let minutes = until.since(last.ended.unwrap()).as_secs() / 60;
    assert_eq!(
        minutes,
        backoff.lasts.as_secs() / 60,
        "held for the backoff from when it stopped"
    );
    (until, (backoff.count, minutes))
}

/// The owner: a Gemini 429 on an API key must not hold the key for an hour. It cools off for
/// about 2 minutes after a first one, doubling on each repeat up to an hour, so a per-minute limit
/// costs minutes and a spent daily quota still ends up held. Nothing starts during a hold.
#[tokio::test(flavor = "multi_thread")]
async fn a_keys_limit_with_no_reset_cools_off_two_minutes_doubling_to_an_hour() {
    let w = World::new(Setup::new(&gemini_key())).await;
    w.send("Start: quota").await;
    let mut holds = Vec::new();
    for limits in 1..=7 {
        let (until, hold) = dev_held(&w, limits).await;
        holds.push(hold);
        w.clock_to(until - Duration::from_secs(1)).await;
        w.settle().await;
        assert_eq!(devs(&w.state()).len(), limits, "still cooling off");
        w.clock_to(until + Duration::from_secs(1)).await;
    }
    assert_eq!(
        holds,
        vec![(1, 2), (2, 4), (3, 8), (4, 16), (5, 32), (6, 60), (7, 60)]
    );
    let s = w.state();
    let task = s.tasks().find(|t| t.task.title == "quota").unwrap();
    assert!(
        matches!(task.state, TaskState::Pending(_) | TaskState::InProgress(_)),
        "not given up"
    );
    w.finish().await;
}

/// The owner: a success resets the cool-off. The chief, alone on a Gemini key, stops on the key's
/// limit at its first message; the driver that takes over once the hold ends answers it; and the
/// limit the next message meets is held for two minutes again, not four. One agent, so nothing
/// else races the turn that completes.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_completed_on_the_key_starts_its_cool_off_again_from_two_minutes() {
    let shape =
        include_str!("../../x100-drivers/fixtures/failures/antigravity-resource-exhausted.txt");
    let script = format!(
        r#"
[harness]
name = "fake-gemini-key"

[[model]]
model = "gemini-4-argon"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 2.0, output = 10.0 }}

[[turn]]
when = {{ input_contains = "second" }}
steps = [{{ fail = "usage_limit", detail = "{shape}" }}]

[[turn]]
when = {{ start_pack_contains = "previous driver" }}
repeat = true
steps = [{{ text = "Answered once the key came back." }}]

[[turn]]
when = {{ input_contains = "first" }}
steps = [{{ fail = "usage_limit", detail = "{shape}" }}]
"#,
        shape = shape.trim()
    );
    let w = World::new(Setup::new(&script)).await;
    let ceo = w.ceo;
    let account = Account::Harness(w.harnesses[0]);
    let chiefs = move |s: &ProjectState| -> Vec<DriverRecord> {
        let a = s.agent(ceo).unwrap();
        a.drivers
            .iter()
            .map(|d| s.driver(*d).unwrap().clone())
            .collect()
    };
    w.say("first").await;
    w.until("the chief's first driver stopped on the limit", move |s| {
        chiefs(s).first().is_some_and(|d| !d.state.is_live())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (until, first) = held(&chiefs(&s)[0]);
    assert_eq!((first.count, first.lasts.as_secs()), (1, 120));
    w.clock_to(until + Duration::from_secs(1)).await;
    w.until("the next driver answered", move |s| {
        chiefs(s).get(1).is_some_and(|d| d.turns > 0)
    })
    .await;
    w.settle().await;
    assert_eq!(
        w.daemon.with_state(|d| d.backoff(&account)),
        None,
        "the completed turn ended the backoff\n{}\n{:#?}",
        w.summary(),
        chiefs(&w.state())
            .iter()
            .map(|d| (&d.state, d.turns))
            .collect::<Vec<_>>()
    );
    w.say("second").await;
    w.until("the second message met the limit", move |s| {
        chiefs(s).iter().filter(|d| !d.state.is_live()).count() == 2
    })
    .await;
    w.settle().await;
    let s = w.state();
    let stopped: Vec<_> = chiefs(&s)
        .into_iter()
        .filter(|d| matches!(d.state, DriverState::Failed(_)))
        .collect();
    assert_eq!(stopped.len(), 2, "{stopped:?}");
    let (_, second) = held(&stopped[1]);
    assert_eq!(
        (second.count, second.lasts.as_secs()),
        (1, 120),
        "back to two minutes after a completed turn"
    );
    w.finish().await;
}

/// T-011: the chief stopped between requests when its cheapest model kept failing, because with
/// no task the failed harness and model were not held against its next driver, which took the
/// same cheapest one again. Now the next driver goes to the other harness and the turn is done.
#[tokio::test(flavor = "multi_thread")]
async fn a_chief_with_no_task_moves_off_a_harness_and_model_that_failed() {
    let broken = r#"
[harness]
name = "fake-broken"

[[model]]
model = "broken"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [{ fail = "run", detail = "broken" }]
"#;
    let healthy = r#"
[harness]
name = "fake-healthy"

[[model]]
model = "healthy"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.5, output = 7.5 }

[[turn]]
repeat = true
steps = [{ text = "Hello." }]
"#;
    let providers = [healthy];
    let mut setup = Setup::new(broken);
    setup.providers = &providers;
    setup.start = Start::New;
    let w = World::new(setup).await;
    let (broken_on, healthy_on) = (w.harnesses[0], w.harnesses[1]);
    w.say("hello").await;
    let ceo = w.ceo;
    w.until("a driver on the healthy harness ran", move |s| {
        s.agent(ceo).unwrap().drivers.iter().any(|d| {
            let r = s.driver(*d).unwrap();
            r.driver.harness == healthy_on && r.turns > 0
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let drivers: Vec<_> = s
        .agent(ceo)
        .unwrap()
        .drivers
        .iter()
        .map(|d| s.driver(*d).unwrap())
        .collect();
    assert_eq!(drivers.len(), 2, "one failed, the next went elsewhere");
    assert_eq!(
        drivers[0].driver.harness, broken_on,
        "the cheaper one first"
    );
    assert!(matches!(drivers[0].state, DriverState::Failed(_)));
    assert_eq!(drivers[1].driver.harness, healthy_on);
    assert!(!matches!(drivers[1].state, DriverState::Failed(_)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_in_a_row_never_give_the_task_up_and_each_waits_for_its_reset() {
    let script = format!(
        r#"
[harness]
name = "fake-subscription"

[[model]]
model = "sub"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ fail = "usage_limit", detail = "You've hit your usage limit · try again in 1 hour" }}]
{TURNS}"#
    );
    let mut setup = Setup::new(&script);
    setup.logins = &[(0, LOGIN)];
    let w = World::new(setup).await;
    w.send("Start: again").await;
    let mut at = START;
    for limits in 1..=5 {
        w.until("Dev waits for the reset", move |s| {
            s.agents().any(|a| {
                a.role == "Dev"
                    && a.drivers.len() == limits
                    && matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
            })
        })
        .await;
        w.settle().await;
        let s = w.state();
        assert_eq!(devs(&s).len(), limits, "nothing retried before the reset");
        let task = s.tasks().find(|t| t.task.title == "again").unwrap();
        assert!(
            matches!(task.state, TaskState::Pending(_) | TaskState::InProgress(_)),
            "the task is not given up after {limits} limits"
        );
        at = at + Duration::from_secs(3600 + 1);
        w.clock_to(at).await;
    }
    w.finish().await;
}

/// The owner's rule: infrastructure never fails a task. A queued agent whose wait for a driver
/// passes its deadline keeps its task in progress and goes on waiting, the builder's list shows
/// it with the reasons, and it starts by itself once capacity returns.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_agent_whose_wait_passes_its_deadline_keeps_its_task_and_starts_when_capacity_returns()
 {
    // The chief's driver stays busy mid-turn and holds the machine's one slot (a warm driver would
    // yield its slot under R17.1, so a running turn is what actually blocks the slot).
    let script = format!(
        r#"{KEY}
[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Does the work.", effort = {{ min = "low", max = "max" }}, budget = 1000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "As named.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ stall = true }},
]
{TURNS}"#
    );
    let mut setup = Setup::new(&script);
    setup.settings.default_wait_deadline = HOUR;
    setup.settings.stall_timeout = Duration::from_secs(86_400);
    setup.serial = false;
    let w = World::new(setup).await;
    w.daemon
        .append(
            x100_core::party::Actor::Builder,
            x100_core::event::DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();
    w.send("Start: capped").await;
    w.until("Dev is queued for the machine", |s| {
        s.agents().any(|a| {
            a.role == "Dev"
                && matches!(&a.state, AgentState::Waiting(Waiting::ForDriver(why))
                    if why.iter().any(|i| matches!(i, Incompatible::MachineFull { .. })))
        })
    })
    .await;
    w.clock_to(START + HOUR).await;
    w.until("Dev is listed as waiting too long", |s| {
        s.waiting()
            .iter()
            .any(|i| i.key() == Key::WaitedTooLong(dev(s)))
    })
    .await;
    let s = w.state();
    let task = s
        .tasks()
        .find(|t| t.task.title == "capped")
        .unwrap()
        .task
        .id;
    // Never started, as its worker never had a driver: Pending, with nothing given up.
    assert!(
        matches!(
            s.task(task).unwrap().state,
            TaskState::Pending(_) | TaskState::InProgress(_)
        ),
        "the task stays with its worker"
    );
    let listed = s
        .waiting()
        .into_iter()
        .find(|i| i.key() == Key::WaitedTooLong(dev(&s)))
        .unwrap();
    assert!(
        matches!(&listed.kind, WaitingKind::Stuck { why: Stuck::WaitedTooLong { why }, .. }
            if why.iter().any(|i| matches!(i, Incompatible::MachineFull { .. }))),
        "listed with its reasons: {listed:?}"
    );
    assert!(
        matches!(
            &s.agent(dev(&s)).unwrap().state,
            AgentState::Waiting(Waiting::ForDriver(_))
        ),
        "Dev goes on waiting"
    );
    assert!(devs(&s).is_empty(), "it never started");
    assert!(
        !w.log().iter().any(|e| matches!(&e.event,
            ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if *t == task)),
        "nothing is reported for it"
    );
    // Capacity returns: Dev takes its task up and reports it done.
    w.daemon
        .append(
            x100_core::party::Actor::Builder,
            x100_core::event::DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 2,
            },
        )
        .unwrap();
    w.orch.reconsider();
    w.until("Dev reports its task", |s| {
        matches!(
            s.task(task).unwrap().state,
            TaskState::InReview(..) | TaskState::Done(..)
        )
    })
    .await;
    let s = w.state();
    let report = match &s.task(task).unwrap().state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!(report.outcome, x100_core::task::Outcome::Completed);
    assert!(
        !s.waiting()
            .iter()
            .any(|i| i.key() == Key::WaitedTooLong(dev(&s))),
        "no longer listed"
    );
    w.finish().await;
}
