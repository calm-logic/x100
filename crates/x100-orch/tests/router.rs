mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::harness::{Blocked, HarnessKind, HarnessModel, ModelChoice, ModelName};
use x100_core::id::AgentId;
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::message::Route;
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{
    EndReason, Incompatible, LeaseEvent, LeaseStart, LeaseState, RetireReason, RunPurpose,
};
use x100_core::settings::DaemonSettings;
use x100_core::task::TaskState;

const CHEAP: &str = r#"
[harness]
name = "fake-cheap"

[[model]]
model = "cheap"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "flaky-" }
steps = [{ text = "Calling the model." }, { fail = "rate_limited", detail = "slow down" }]
"#;

const DEAR: &str = r#"
[harness]
name = "fake-dear"

[[model]]
model = "dear"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high", "max"]
price = { input = 5.0, output = 25.0 }
"#;

const TURNS: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: " }
steps = [
  { call = { delegate = { name = "Dev", task = { new = { title = "{{input:Start}}", ask = "As named.", attachments = [] } }, effort = "{{input:Level}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed to Dev." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Next: " }
repeat = true
steps = [
  { call = { delegate = { reuse = "{{input:Run}}", task = { new = { title = "{{input:Next}}", ask = "As named.", attachments = [] } }, effort = "{{input:Level}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed to Dev." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Team: " }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "costly-a", ask = "a", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Team formed." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Both: " }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "costly-b", ask = "b", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Product", task = { new = { title = "spec-b", ask = "b", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pair: " }
steps = [
  { call = { delegate = { name = "Ann", task = { new = { title = "pair-a", ask = "a", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Ben", task = { new = { title = "pair-b", ask = "b", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }
repeat = true
steps = [{ text = "noted" }]

# Anything else the project lead is told, such as an agent waiting for a connection, it notes.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { input_contains = "mid-" }
repeat = true
steps = [
  { context = 110000 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Half full." } } },
]

[[turn]]
when = { input_contains = "big-" }
repeat = true
steps = [
  { context = 150000 },
  { call = { task = { update = { task = "{{input:Task}}", progress = { note = "Half of the big job is done.", done = 50 } } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The big job is done." } } },
]

[[turn]]
when = { input_contains = "costly-" }
repeat = true
steps = [
  { usage = { input = 10, output = 1, cost_micros = 2000000 } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Spent a lot." } } },
]

[[turn]]
when = { input_contains = "Task: " }
repeat = true
steps = [
  { context = 10000 },
  { call = { load_skill = { name = "x100:activity" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]
"#;

fn lookup(w: &World, agent: AgentId, needle: &str) -> String {
    w.store
        .threads
        .read_agent(agent, None, 1000)
        .unwrap()
        .into_iter()
        .find_map(|(_, row)| match row.body {
            x100_core::thread::ItemBody::ToolResult {
                output,
                is_error: false,
                ..
            } if output.contains(needle) => Some(output),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing lookup {needle}"))
}

fn cheap() -> String {
    format!("{CHEAP}{TURNS}")
}

fn dear() -> String {
    format!("{DEAR}{TURNS}")
}

fn on(w: &World, provider: usize, model: &str) -> HarnessModel {
    HarnessModel {
        harness: w.harnesses[provider],
        model: ModelName(model.into()),
    }
}

async fn world(allowed: Option<&[usize]>, budget: Money) -> World {
    world_on(allowed, budget, &[], DaemonSettings::default()).await
}

async fn world_on(
    allowed: Option<&[usize]>,
    budget: Money,
    logins: &[(usize, &str)],
    settings: DaemonSettings,
) -> World {
    let (cheap, dear) = (cheap(), dear());
    let providers = [dear.as_str()];
    let mut setup = Setup::new(&cheap);
    setup.providers = &providers;
    setup.allowed = allowed;
    setup.budget = budget;
    setup.logins = logins;
    setup.settings = DaemonSettings {
        default_wait_deadline: setup.settings.default_wait_deadline,
        ..settings
    };
    World::new(setup).await
}

async fn next(w: &World, title: &str, level: &str) {
    let s = w.state();
    let dev = agent(&s, "Dev");
    let run = s
        .runs()
        .filter(|r| r.run.agent == dev)
        .max_by_key(|r| r.opened_at)
        .expect("Dev's latest run")
        .run
        .id;
    say(w, &format!("Next: {title}\nLevel: {level}\nRun: {run}")).await;
}

async fn say(w: &World, body: &str) {
    w.send(body).await;
}

fn leases(s: &ProjectState, agent: AgentId) -> Vec<&LeaseRecord> {
    s.agent(agent)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .collect()
}

fn of(d: &LeaseRecord) -> (HarnessModel, Effort) {
    let model = HarnessModel {
        harness: d.grant.harness,
        model: d.grant.model.clone(),
    };
    (model, d.grant.effort)
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn waiting_for_room(s: &ProjectState, agent: AgentId) -> Option<Vec<Incompatible>> {
    match &s.agent(agent)?.state {
        AgentState::Waiting(Waiting::ForRoom(why)) => Some(why.clone()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_task_reusing_the_first_run_resumes_its_session_in_a_new_connection() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    next(&w, "mid-second", "low").await;
    w.until("the second task is done", |s| done(s, "mid-second"))
        .await;
    w.settle().await;
    let s = w.state();
    let dev = agent(&s, "Dev");
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 2, "a connection for each task");
    let task = |title: &str| s.tasks().find(|t| t.task.title == title).map(|t| t.task.id);
    assert_eq!(ds[0].run.task, task("first"));
    assert_eq!(ds[1].run.task, task("mid-second"));
    assert_eq!(
        ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::AssignmentEnded))
    );
    assert_eq!(ds[1].grant.why, LeaseStart::Resumed { from: ds[0].lease });
    assert_eq!(
        s.run(ds[1].lease.run).and_then(|r| r.run.continues),
        Some(ds[0].lease.run)
    );
    assert_eq!(ds[1].session, ds[0].session, "the same session goes on");
    for d in &ds {
        assert_eq!(of(d), (on(&w, 0, "cheap"), Effort::Low), "the cheapest");
        assert_eq!(d.turns, 1);
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resumed_agent_receives_its_new_image_assignment_in_the_initial_context() {
    let script = cheap()
        .replace("delegate = { reuse =", "delegate = { image_generation = true, reuse =")
        .replace(r#"when = { input_contains = "mid-" }"#, r#"when = { resumed = true, initial_context_contains = "You are the image subagent on a Codex login.", input_contains = "mid-" }"#)
        .replace(r#"when = { input_contains = "Task: " }"#, r#"when = { resumed = false, input_contains = "Task: " }"#);
    let mut setup = Setup::new(&script);
    setup.logins = &[(0, "fake-login")];
    let w = World::new(setup).await;
    let mut h = w.daemon.state().harness(harness_id(0)).unwrap().clone();
    h.kind = HarnessKind::CodexTerminal;
    w.daemon
        .append(Actor::Daemon, DaemonEvent::HarnessUpdated(h))
        .unwrap();
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    next(&w, "mid-image", "low").await;
    w.until("the resumed image task is done", |s| done(s, "mid-image"))
        .await;
    let s = w.state();
    let dev = leases(&s, agent(&s, "Dev"));
    assert_eq!(dev[1].grant.why, LeaseStart::Resumed { from: dev[0].lease });
    assert!(
        w.initial_context(dev[0].lease)
            .unwrap()
            .contains("A Codex login is a potential route.")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_whose_warm_period_ended_before_the_project_heard_its_turn_end_is_retired() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    let dev = agent(&w.state(), "Dev");
    let release = w.orch.hold_turn_end_notices_of(move |a| a == dev);
    next(&w, "second", "low").await;
    w.until(
        "the developer reported the second task and went warm",
        |s| {
            let reported = s
                .tasks()
                .any(|t| t.task.title == "second" && matches!(t.state, TaskState::InReview(..)));
            reported
                && leases(s, dev)
                    .last()
                    .is_some_and(|d| d.state == LeaseState::Warm)
        },
    )
    .await;
    w.clock_to(START + Duration::from_secs(600)).await;
    release.send(true).expect("the connection is waiting");
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        leases(&s, dev)
            .last()
            .expect("the developer's connection")
            .state,
        LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_task_needing_more_effort_gets_a_connection_at_that_effort() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    next(&w, "second", "max").await;
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    let s = w.state();
    let ds = leases(&s, agent(&s, "Dev"));
    assert_eq!(ds.len(), 2);
    assert_eq!(
        ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::AssignmentEnded))
    );
    assert_eq!(of(ds[1]), (on(&w, 1, "dear"), Effort::Max));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_connection_ends_with_its_task_and_its_reuse_starts_fresh_naming_the_earlier_thread()
{
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: big-one\nLevel: low").await;
    w.until("the big task is done", |s| done(s, "big-one"))
        .await;
    w.settle().await;
    let dev = agent(&w.state(), "Dev");
    assert_eq!(
        leases(&w.state(), dev)[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::AssignmentEnded))
    );
    next(&w, "second", "low").await;
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    let s = w.state();
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 2);
    let first = ds[0].lease;
    assert!(
        !w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Lease { lease, event: LeaseEvent::Compacted } if *lease == first
        )),
        "a connection that ended with its task is not compacted"
    );
    assert_eq!(
        ds[1].grant.why,
        LeaseStart::Continued {
            from: ds[0].lease.run,
            why: x100_core::run::NotResumed::NoSession,
        }
    );
    assert_ne!(
        ds[1].session, ds[0].session,
        "a full session is not resumed"
    );
    let pack = w
        .initial_context(ds[1].lease)
        .expect("the new connection's start pack");
    assert!(
        pack.contains(&format!("Continues: {}\n", ds[0].lease.run)),
        "{pack}"
    );
    assert!(!pack.contains("YOUR RECENT TASKS"));
    assert_eq!(pack.matches("The big job is done.").count(), 1);
    let pack = lookup(&w, dev, "Recent tasks:");
    assert!(pack.contains("\"big-one\""), "{pack}");
    assert!(pack.contains("Report: The big job is done."), "{pack}");
    assert!(
        pack.contains("Last note: Half of the big job is done."),
        "{pack}"
    );
    w.finish().await;
}

async fn waiting_for_max() -> (World, AgentId) {
    let allowed: &[usize] = &[0];
    let w = world(Some(allowed), Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: max").await;
    let dev = |s: &ProjectState| s.agents().find(|a| a.name == "Dev").map(|a| a.id);
    w.until("Dev waits for a connection", |s| {
        dev(s).is_some_and(|d| waiting_for_room(s, d).is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let dev = dev(&s).unwrap();
    assert_eq!(
        waiting_for_room(&s, dev).unwrap(),
        vec![Incompatible::NoEffortInRange, Incompatible::NothingAllowed],
        "every rule that excluded something says so"
    );
    assert!(leases(&s, dev).is_empty());
    let told = w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::NoRoom { agent: a, .. }, .. } }
            if *agent == s.project().unwrap().lead && *a == dev)
    });
    assert!(told, "the project lead is told");
    let deadline = s.jobs().any(|j| {
        matches!(&j.job.does, ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent }) if *agent == dev)
            && matches!(j.state, JobState::Scheduled { .. })
    });
    assert!(deadline, "the wait for a connection has a deadline");
    (w, dev)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_compatible_the_agent_waits_its_parent_is_told_and_it_starts_when_a_setting_changes()
 {
    let (w, dev) = waiting_for_max().await;
    let allow = SettingChange::Allow {
        harness: w.harnesses[1],
        allowed: true,
    };
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(allow))
        .unwrap();
    w.until("the task is done", |s| done(s, "first")).await;
    let s = w.state();
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 1);
    assert_eq!(of(ds[0]), (on(&w, 1, "dear"), Effort::Max));
    let found = w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::RoomFound } if *agent == dev)
    });
    assert!(found);
    let open_deadline = s.jobs().any(|j| {
        matches!(&j.job.does, ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent }) if *agent == dev)
            && matches!(j.state, JobState::Scheduled { .. })
    });
    assert!(!open_deadline, "its deadline is called off");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_at_its_cap_evicts_a_warm_connection_and_resumes_it_within_the_cap() {
    const LOGIN: &str = "/home/builder/.cheap";
    let allowed: &[usize] = &[0];
    let one = DaemonSettings {
        terminal_connections_per_login: 1,
        ..DaemonSettings::default()
    };
    let w = world_on(Some(allowed), Money::from_dollars(50), &[(0, LOGIN)], one).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the task is done", |s| done(s, "first")).await;
    let lead = w.state().project().unwrap().lead;
    w.until("the project lead has its slot back", |s| {
        leases(s, lead).len() > 1
    })
    .await;
    w.settle().await;
    let s = w.state();
    let dev = agent(&s, "Dev");
    let lead_ds = leases(&s, lead);
    let dev_ds = leases(&s, dev);
    assert_eq!(
        lead_ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
        "the project lead's warm connection yielded its slot to Dev"
    );
    assert_eq!(of(dev_ds[0]), (on(&w, 0, "cheap"), Effort::Low));
    assert_eq!(
        dev_ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
        "Dev's warm connection yielded its slot back to the project lead"
    );
    assert_eq!(
        lead_ds[1].grant.why,
        x100_core::run::LeaseStart::Resumed {
            from: lead_ds[0].lease
        },
        "the project lead resumed its evicted session before the prompt cache expired"
    );
    let lives = |s: &ProjectState| s.leases().filter(|d| d.state.is_live()).count();
    let mut most = 0;
    let mut replay = ProjectState::default();
    for e in w.log() {
        replay.apply(&e).unwrap();
        most = most.max(lives(&replay));
    }
    assert_eq!(most, 1, "never two live on the login");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leaf_held_back_by_a_login_that_keeps_slots_never_retires_its_delegators_warm_connection()
{
    const LOGIN: &str = "/home/builder/.cheap";
    let allowed: &[usize] = &[0];
    let (cheap, dear) = (cheap(), dear());
    let providers = [dear.as_str()];
    let mut setup = Setup::new(&cheap);
    setup.providers = &providers;
    setup.allowed = Some(allowed);
    setup.logins = &[(0, LOGIN)];
    setup.serial = false;
    setup.settings.terminal_connections_per_login = 2;
    let w = World::new(setup).await;
    w.send("Pair: two\nLevel: low").await;
    let reported = |s: &ProjectState, title: &str| {
        s.tasks().any(|t| {
            t.task.title == title
                && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
        })
    };
    w.until("both agents have reported", |s| {
        reported(s, "pair-a") && reported(s, "pair-b")
    })
    .await;
    let s = w.state();
    let (lead, ann, ben) = (
        s.project().unwrap().lead,
        agent(&s, "Ann"),
        agent(&s, "Ben"),
    );
    let mut held = false;
    let mut replay = ProjectState::default();
    for e in w.log() {
        replay.apply(&e).unwrap();
        held |= [ann, ben].into_iter().any(|a| {
            waiting_for_room(&replay, a).is_some_and(|why| {
                why.iter().any(|i| {
                    matches!(
                        i,
                        Incompatible::LoginFull { .. }
                            | Incompatible::LoginKeptForDelegators { .. }
                    )
                })
            })
        });
    }
    assert!(held, "one of the two waited for the login");
    assert!(
        leases(&s, lead)
            .iter()
            .all(|d| d.state != LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded))),
        "the project lead's warm connection was never retired for them"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_a_range_changes_the_next_decision() {
    let (w, dev) = waiting_for_max().await;
    let range = EffortRange::new(Effort::Low, Effort::High).unwrap();
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::Effort(range)),
        )
        .unwrap();
    w.until("the task is done", |s| done(s, "first")).await;
    let s = w.state();
    assert_eq!(of(leases(&s, dev)[0]), (on(&w, 0, "cheap"), Effort::High));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_for_a_connection_past_its_deadline_gives_nothing_up() {
    let (w, dev) = waiting_for_max().await;
    w.clock_to(START + 8 * 24 * HOUR).await;
    w.until("the deadline fires", |s| {
        s.jobs().any(|j| {
            matches!(&j.job.does, ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent }) if *agent == dev)
                && j.state == JobState::Done
        })
    })
    .await;
    let s = w.state();
    let task = s.tasks().find(|t| t.task.title == "first").unwrap();
    assert!(
        matches!(task.state, TaskState::Pending(_) | TaskState::InProgress(_)),
        "{:?}",
        task.state
    );
    assert_eq!(
        waiting_for_room(&s, dev).unwrap(),
        vec![Incompatible::NoEffortInRange, Incompatible::NothingAllowed],
        "it goes on waiting"
    );
    assert!(
        s.waiting()
            .iter()
            .any(|i| i.key() == x100_core::fold::Key::NoRoom(dev)),
        "listed for the builder"
    );
    let allow = SettingChange::Allow {
        harness: w.harnesses[1],
        allowed: true,
    };
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(allow))
        .unwrap();
    w.until("the task is done", |s| done(s, "first")).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_at_its_total_starts_nothing() {
    let w = world(None, Money::from_dollars(1)).await;
    w.send("Start: costly-x\nLevel: low").await;
    w.until("the project reaches its total", |s| {
        s.budget().is_some_and(|b| b.project.stopped)
    })
    .await;
    let lead = w.lead;
    w.until("the project lead waits for a connection", |s| {
        waiting_for_room(s, lead).is_some()
    })
    .await;
    w.settle().await;
    let before = w.state().leases().count();
    next(&w, "more", "low").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(s.leases().count(), before, "nothing new starts");
    assert_eq!(
        waiting_for_room(&s, lead).unwrap(),
        vec![Incompatible::Budget]
    );
    let notices: Vec<_> = s
        .messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert!(
        notices
            .iter()
            .any(|b| b.contains("has reached its usage limit")),
        "the daemon posts the notice in the chat: {notices:?}"
    );
    assert_eq!(
        w.log()
            .iter()
            .filter(|e| matches!(e.event, ProjectEvent::BudgetSpent))
            .count(),
        1
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_and_model_that_fail_with_a_provider_error_are_skipped_until_their_cool_off_ends()
{
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: flaky-one\nLevel: low").await;
    w.until("the task is done", |s| done(s, "flaky-one")).await;
    w.settle().await;
    let cheap = on(&w, 0, "cheap");
    let cooling = w.daemon.with_state(|d| d.cooling_off(&cheap).cloned());
    let cooling = cooling.expect("the cheap model cools off for every project");
    let s = w.state();
    let dev = agent(&s, "Dev");
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 2);
    assert!(matches!(ds[0].state, LeaseState::Failed(_)));
    assert_eq!(
        of(ds[1]),
        (on(&w, 1, "dear"), Effort::Low),
        "the dear one meanwhile"
    );

    w.clock_to(START + Duration::from_secs(400)).await;
    next(&w, "during", "low").await;
    w.until("the task is done", |s| done(s, "during")).await;
    w.settle().await;
    let s = w.state();
    let last = leases(&s, dev).last().map(|d| of(d).0).unwrap();
    assert_eq!(last, on(&w, 1, "dear"));

    w.clock_to(cooling.cool_off.until + Duration::from_secs(600))
        .await;
    assert!(w.daemon.with_state(|d| d.cooling_off(&cheap).is_none()));
    w.settle().await;
    next(&w, "after", "low").await;
    w.until("the task is done", |s| done(s, "after")).await;
    let s = w.state();
    let last = leases(&s, dev).last().map(|d| of(d)).unwrap();
    assert_eq!(last, (cheap, Effort::Low));
    w.finish().await;
}

const DELEGATED_TIERS: &str = r#"
[harness]
name = "fake-delegated-tiers"

[[model]]
model = "parent-top"
tier = "top"
context_window = 200000
efforts = ["high"]
price = { input = 20.0, output = 20.0 }

[[model]]
model = "mid-cheap"
tier = "mid"
context_window = 200000
efforts = ["low", "high"]
price = { input = 5.0, output = 5.0 }

[[model]]
model = "small"
tier = "small"
context_window = 200000
efforts = ["low", "high"]
price = { input = 1.0, output = 1.0 }
"#;

const DELEGATED_TURNS: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pick the top model" }
steps = [{ text = "Ready." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Try tier routing" }
steps = [
  { call = { delegate = { name = "Manager", task = { new = { title = "Manages", ask = "Start the leaf.", attachments = [] } }, effort = "high" } }, save = "lead" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Manager." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Manager\n", input_contains = "Start the leaf." }
steps = [
  { call = { load_skill = { name = "x100:models" } } },
  { call = { delegate = { name = "Leaf", task = { new = { title = "Leaf work", ask = "Do the work.", attachments = [] } }, effort = "low" } }, save = "leaf" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Leaf." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Leaf\n", input_contains = "Do the work." }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_delegate_goes_one_tier_below_its_delegators_actual_tier() {
    let script = format!("{DELEGATED_TIERS}{DELEGATED_TURNS}");
    let w = delegated_world(&script, &[]).await;
    w.until("leaf work is reported", |s| reported(s, "Leaf work"))
        .await;
    let s = w.state();
    let parent_tier = |title: &str| {
        let task = s.tasks().find(|t| t.task.title == title).unwrap();
        task.state.assignment().unwrap().parent_tier
    };
    assert_eq!(parent_tier("Manages"), Some(x100_core::harness::Tier::Top));
    assert_eq!(
        parent_tier("Leaf work"),
        Some(x100_core::harness::Tier::Mid)
    );
    let manager = &leases(&s, role_id(&s, "Manager"))[0];
    assert_eq!(manager.grant.model.0, "mid-cheap");
    assert_eq!(manager.grant.effort, Effort::High);
    let leaf = &leases(&s, role_id(&s, "Leaf"))[0];
    assert_eq!(leaf.grant.model.0, "small");
    assert_eq!(leaf.grant.effort, Effort::Low);
    let pack = w.initial_context(manager.lease).unwrap();
    assert!(pack.contains(
        "Your connection uses `mid-cheap` on the Mid tier. The automatic target for the agents \
         you delegate to is Small."
    ));
    assert!(!pack.contains("architecture, security, concurrency or merge"));
    let system = w.system_prompt(manager.lease).unwrap();
    assert!(system.contains("x100:models"));
    assert!(!system.contains("mid-cheap"));
    let pack = lookup(&w, manager.run.agent, "Allowed models and efforts");
    assert!(pack.contains("mid-cheap") && pack.contains("small"));
    assert!(pack.contains("architecture, security, concurrency or merge"));
    assert!(!pack.contains("Opus for agents that delegate and Sonnet for the rest"));
    assert!(pack.contains("other allowed harnesses so the task can fail over"));
    assert!(
        w.initial_context(leaf.lease)
            .unwrap()
            .contains("Your connection uses `small` on the Small tier.")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_takes_its_delegators_tier_not_its_authors() {
    let script = format!("{DELEGATED_TIERS}{DELEGATED_TURNS}");
    let w = delegated_world(&script, &[]).await;
    w.until("leaf work is merged", |s| {
        s.tasks()
            .any(|t| t.task.title == "Leaf work" && t.merged.is_some())
    })
    .await;
    let s = w.state();
    let leaf_work = s
        .tasks()
        .find(|t| t.task.title == "Leaf work")
        .unwrap()
        .task
        .id;
    let review = s
        .runs()
        .find(|r| r.run.purpose == RunPurpose::Review && r.run.task == Some(leaf_work))
        .expect("the leaf's report opened a Review run");
    let granted: Vec<String> = s
        .leases_of_run(review.run.id)
        .map(|l| l.grant.model.0.clone())
        .collect();
    assert_eq!(
        granted,
        vec!["mid-cheap".to_owned()],
        "the Review run is on Manager's Mid tier, not Leaf's Small"
    );
    let lease = s.leases_of_run(review.run.id).next().unwrap().lease;
    assert!(
        !w.initial_context(lease)
            .unwrap()
            .contains("CODEX IMAGE GENERATION")
    );
    assert_eq!(
        leases(&s, role_id(&s, "Leaf"))[0].grant.model.0,
        "small",
        "while the author ran a tier below"
    );
    w.finish().await;
}

async fn delegated_world(script: &str, providers: &[&str]) -> World {
    let mut setup = Setup::new(script);
    setup.providers = providers;
    let w = World::new(setup).await;
    delegate_from_top(&w, false).await;
    w
}

async fn delegate_from_top(w: &World, fix_subagents: bool) {
    w.orch
        .send_chat_with(
            w.project,
            "Pick the top model".into(),
            vec![],
            None,
            Some(x100_core::message::ChatPick {
                model: Some(ModelName("parent-top".into())),
                effort: Some(Effort::High),
                fix_subagents,
            }),
        )
        .await
        .unwrap();
    w.settle().await;
    w.send("Try tier routing").await;
}

fn role_id(s: &ProjectState, role: &str) -> AgentId {
    s.agents().find(|a| a.name == role).unwrap().id
}

fn reported(s: &ProjectState, title: &str) -> bool {
    s.tasks().any(|t| {
        t.task.title == title && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
    })
}

fn tier_model(model: &str, tier: &str, efforts: &str, price: u8) -> String {
    format!(
        r#"
[[model]]
model = "{model}"
tier = "{tier}"
context_window = 200000
efforts = [{efforts}]
price = {{ input = {price}.0, output = {price}.0 }}
"#
    )
}

fn leaf_model(entry: &str) -> String {
    DELEGATED_TURNS.replace(
        r#"effort = "low" } }, save = "leaf""#,
        &format!(r#"effort = "low", models = [{{ {entry} }}] }} }}, save = "leaf""#),
    )
}

async fn image_world(turns: &str, allowed: bool, model: &str) -> World {
    let primary = format!("{DELEGATED_TIERS}{turns}");
    let provider = |price| {
        let outside = tier_model("outside", "top", r#""max""#, 1);
        let efforts = if price == 1 {
            r#""low", "medium", "high""#
        } else {
            r#""max", "medium""#
        };
        let image = tier_model(model, "top", efforts, price);
        format!("[harness]\nname = \"images\"\n{outside}{image}{turns}")
    };
    let api = provider(1);
    let login = provider(10);
    let providers = [api.as_str(), &login, &login, &login];
    let mut setup = Setup::new(&primary);
    setup.providers = &providers;
    setup.logins = &[(2, "fake-image-login"), (3, "fake-blocked-login")];
    if !allowed {
        setup.allowed = Some(&[0, 1, 4]);
    }
    let w = World::new(setup).await;
    let daemon = w.daemon.state();
    let mut events = Vec::new();
    for n in 0..=4 {
        let mut h = daemon.harness(harness_id(n)).unwrap().clone();
        h.kind = if n == 0 {
            HarnessKind::ClaudeCode
        } else if n == 1 {
            h.credential = Some(x100_core::id::CredentialRef::from_u128(1));
            HarnessKind::Codex
        } else {
            HarnessKind::CodexTerminal
        };
        if n == 2 {
            let mut absent = h.clone();
            absent.id = harness_id(5);
            events.push(DaemonEvent::HarnessAdded(absent));
        }
        events.push(DaemonEvent::HarnessUpdated(h));
    }
    events.push(DaemonEvent::HarnessBlocked {
        harness: harness_id(3),
        why: Blocked::LoginNeeded,
    });
    w.daemon
        .append_all(events.into_iter().map(|e| (Actor::Daemon, e)).collect())
        .unwrap();
    for change in [
        SettingChange::Allow {
            harness: harness_id(5),
            allowed: true,
        },
        SettingChange::Effort(EffortRange::NEW_PROJECT),
    ] {
        w.store
            .log
            .append(Actor::Builder, ProjectEvent::SettingChanged(change))
            .unwrap();
    }
    w
}

fn image_turns(turns: &str) -> String {
    turns
        .replace(
            r#"name = "Leaf", task"#,
            r#"name = "Leaf", image_generation = true, task"#,
        )
        .replace("Do the work.", "Generate an original image.")
}

fn full_login(
    w: &World,
    agent: AgentId,
    trial: bool,
) -> Result<x100_router::Decision, Vec<Incompatible>> {
    use x100_router::{Installed, Need, Occupancy, choose, pick_for, slot};
    let mut project = ProjectState::default();
    for event in w.log() {
        project.apply(&event).unwrap();
        if project.current_task(agent).is_some() {
            break;
        }
    }
    let task = project.current_task(agent).expect("delegation").task.id;
    let daemon = w.daemon.state();
    let installed = Installed {
        machine: MACHINE,
        harnesses: w.harnesses.iter().copied().collect(),
    };
    let mut occupancy = Occupancy::default();
    let login = slot(&daemon, harness_id(2), MACHINE);
    for _ in 0..daemon.settings().terminal_connections_per_login {
        occupancy.take(&login);
    }
    if trial {
        occupancy.allow_trial(harness_id(3));
    }
    let world = x100_router::World {
        project: &project,
        daemon: &daemon,
        installed: &installed,
        occupancy: &occupancy,
        now: START,
        room: None,
    };
    let need = Need {
        agent,
        task: Some(task),
        purpose: RunPurpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        pick: pick_for(&project, agent, RunPurpose::Work),
        advisory_effort: None,
        wider_than: None,
        resumes: None,
    };
    choose(&world, &need)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_image_task_keeps_its_login_when_handed_on_whole() {
    let turns = image_turns(DELEGATED_TURNS).replace(
        r#"{ call = { report = { task = "{{input:Task}}""#,
        r#"{ call = { delegate = { name = "Painter", task = { held = "{{input:Task}}" }, effort = "low" } } },
]
[[turn]]
when = { start_pack_contains = "NAME: Painter\n" }
steps = [
  { call = { report = { task = "{{input:Task}}""#,
    );
    let w = image_world(&turns, true, "illustrator").await;
    delegate_from_top(&w, false).await;
    w.until("the new holder reports the artwork", |s| {
        reported(s, "Leaf work")
    })
    .await;
    let s = w.state();
    let task = s.tasks().find(|t| t.task.title == "Leaf work").unwrap();
    let assignment = task.state.assignment().unwrap();
    assert_eq!(assignment.assignee, role_id(&s, "Painter"));
    assert!(assignment.image_generation);
    assert_eq!(
        leases(&s, assignment.assignee)[0].grant.harness,
        harness_id(2)
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_delegation_waits_for_the_login_even_with_a_cheaper_key_and_a_fixed_model() {
    use x100_core::run::Chosen;
    let listed = leaf_model(&format!(
        r#"harness = "{}", model = "illustrator", effort = "medium""#,
        harness_id(2)
    ));
    for (model, fixed, script) in [
        ("illustrator", false, listed.as_str()),
        ("parent-top", true, DELEGATED_TURNS),
    ] {
        let turns = image_turns(script);
        let w = image_world(&turns, true, model).await;
        delegate_from_top(&w, fixed).await;
        w.until("the image task is reported", |s| reported(s, "Leaf work"))
            .await;
        let s = w.state();
        let task = s.tasks().find(|t| t.task.title == "Leaf work").unwrap();
        let assignment = task.state.assignment().unwrap();
        assert!(assignment.image_generation);
        let leaf = leases(&s, assignment.assignee)[0];
        assert_eq!(of(leaf), (on(&w, 2, model), Effort::Medium));
        if fixed {
            assert!(assignment.models.is_empty());
            assert_eq!(leaf.grant.chosen, Chosen::Fixed);
            assert_eq!(of(leases(&s, w.lead)[0]).0, on(&w, 1, model));
        } else {
            assert_eq!(
                assignment.models,
                vec![ModelChoice {
                    harness: Some(harness_id(2)),
                    model: ModelName(model.into()),
                    effort: Effort::Medium,
                }]
            );
            assert_eq!(leaf.grant.chosen, Chosen::List { entry: 0 });
        }
        let wait = full_login(&w, assignment.assignee, false).unwrap_err();
        assert!(
            wait.iter()
                .any(|reason| matches!(reason, Incompatible::LoginFull { .. })),
            "{wait:?}"
        );
        assert!(x100_core::run::RoomWait::of(&wait).clears_by_itself());
        let x100_router::Decision::Start { choice, .. } =
            full_login(&w, assignment.assignee, true).unwrap()
        else {
            panic!("expected the recovered login")
        };
        assert_eq!(choice.harness, harness_id(3));
        assert_eq!(choice.effort, Effort::Medium);
        for agent in [w.lead, role_id(&s, "Manager")] {
            let pack = w.initial_context(leases(&s, agent)[0].lease).unwrap();
            let system = w.system_prompt(leases(&s, agent)[0].lease).unwrap();
            assert!(system.contains("use x100's `delegate` with `image_generation: true`"));
            assert!(pack.contains("A Codex login is a potential route."));
            assert!(pack.contains("Omit `models`."));
            assert!(system.contains("Never ask the builder for an API key"));
            assert!(system.contains("use a paid fallback or silently substitute stock images"));
            assert!(!pack.contains("fake-image-login"));
        }
        let pack = w.initial_context(leaf.lease).unwrap();
        assert!(pack.contains("You are the image subagent on a Codex login."));
        assert!(pack.contains("If present, use `image_gen` directly."));
        assert!(pack.contains("Do not delegate it again"));
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_work_without_a_model_list_queues_until_the_login_allowance_resets() {
    use x100_core::capacity::{Account, UsageWindow};
    use x100_core::id::JobId;
    use x100_core::money::Percent;
    use x100_core::run::RoomWait;

    let turns = image_turns(DELEGATED_TURNS);
    let w = image_world(&turns, true, "illustrator").await;
    let daemon = w.daemon.state();
    let account = Account::of(daemon.harness(harness_id(2)).unwrap());
    let reset = START + Duration::from_secs(60);
    let window = UsageWindow {
        name: "test".into(),
        used: Percent::ALL,
        resets_at: Some(reset),
        models: None,
    };
    w.daemon
        .append_all(x100_router::heard(
            &daemon,
            &account,
            vec![window],
            None,
            None,
            START,
            || JobId::from_u128(37),
        ))
        .unwrap();
    delegate_from_top(&w, false).await;
    w.until("the image task waits for its login", |s| {
        s.agents().any(|a| {
            a.name == "Leaf"
                && waiting_for_room(s, a.id).is_some_and(|why| {
                    RoomWait::of(&why)
                        == RoomWait::Queued {
                            expected: Some(reset),
                        }
                })
        })
    })
    .await;
    let leaf = w.agent("Leaf");
    assert!(leases(&w.state(), leaf).is_empty());
    w.clock_to(reset).await;
    w.until("the image task runs after the reset", |s| {
        reported(s, "Leaf work")
    })
    .await;
    let s = w.state();
    let connections = leases(&s, leaf);
    assert_eq!(connections.len(), 1);
    assert_eq!(
        of(connections[0]),
        (on(&w, 2, "illustrator"), Effort::Medium)
    );
    assert!(connections[0].started >= reset);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_codex_login_still_allows_ordinary_work_to_fall_back() {
    let turns = leaf_model(&format!(
        r#"harness = "{}", model = "illustrator", effort = "medium""#,
        harness_id(2)
    ));
    let w = image_world(&turns, true, "illustrator").await;
    delegate_from_top(&w, false).await;
    w.until("leaf work is reported", |s| reported(s, "Leaf work"))
        .await;
    let leaf = w.agent("Leaf");
    assert_eq!(of(leases(&w.state(), leaf)[0]).0, on(&w, 2, "illustrator"));
    let x100_router::Decision::Start { choice, .. } = full_login(&w, leaf, false).unwrap() else {
        panic!("expected a fresh connection")
    };
    assert_eq!(choice.harness, harness_id(0));
    assert_eq!(choice.model.0, "small");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_delegation_requires_an_allowed_login_that_the_chat_pick_permits() {
    let turns = image_turns(DELEGATED_TURNS);
    for (allowed, fixed, reason) in [
        (false, false, "installed Codex login"),
        (true, true, "Fix subagents requires `parent-top`"),
    ] {
        let w = image_world(&turns, allowed, "illustrator").await;
        delegate_from_top(&w, fixed).await;
        w.until("the image delegation is refused", |s| {
            s.actions()
                .any(|a| a.error.as_deref().is_some_and(|e| e.contains(reason)))
        })
        .await;
        let s = w.state();
        assert!(!s.agents().any(|a| a.name == "Leaf"));
        assert!(!s.tasks().any(|t| t.task.title == "Leaf work"));
        for agent in [w.lead, role_id(&s, "Manager")] {
            let pack = w.initial_context(leases(&s, agent)[0].lease).unwrap();
            assert!(pack.contains(reason));
            assert!(!pack.contains("A Codex login is a potential route."));
        }
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delegated_tier_precedes_price_and_ties_use_the_harness_id() {
    let primary = format!("{DELEGATED_TIERS}{DELEGATED_TURNS}");
    let provider = |name, model| {
        let offer = tier_model(model, "mid", r#""low", "high""#, 2);
        format!("[harness]\nname = \"{name}\"\n{offer}{DELEGATED_TURNS}")
    };
    let one = provider("alternate-one", "mid-one");
    let two = provider("alternate-two", "mid-two");
    let w = delegated_world(&primary, &[&one, &two]).await;
    w.until("leaf work is reported", |s| reported(s, "Leaf work"))
        .await;
    let s = w.state();
    let manager = &leases(&s, role_id(&s, "Manager"))[0].grant;
    assert_eq!(manager.harness, harness_id(1));
    assert_eq!(manager.model.0, "mid-one");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delegated_tiers_step_down_before_stepping_up() {
    use x100_core::harness::Tier;
    use x100_core::run::Chosen;

    for (small_effort, actual, model) in [
        (r#""high""#, Tier::Small, "small"),
        (r#""low""#, Tier::Top, "parent-top"),
    ] {
        let top = tier_model("parent-top", "top", r#""high""#, 1);
        let small = tier_model("small", "small", small_effort, 9);
        let script = format!("[harness]\nname = \"fallback\"\n{top}{small}{DELEGATED_TURNS}");
        let w = delegated_world(&script, &[]).await;
        w.until("the manager has a connection", |s| {
            s.agents()
                .any(|a| a.name == "Manager" && !a.leases.is_empty())
        })
        .await;
        let s = w.state();
        let manager = &leases(&s, role_id(&s, "Manager"))[0].grant;
        assert_eq!(manager.model.0, model);
        assert_eq!(
            manager.chosen,
            Chosen::Delegated {
                target: Tier::Mid,
                actual,
                past_list: false,
            }
        );
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exhausted_list_tries_the_preferred_tier_before_retrying_a_failed_entry() {
    use x100_core::harness::Tier;
    use x100_core::run::Chosen;

    let turns = leaf_model(r#"model = "listed", effort = "low""#);
    let primary = format!("{DELEGATED_TIERS}{turns}");
    let listed = tier_model("listed", "top", r#""low""#, 50);
    let failing = format!(
        r#"[harness]
name = "listed-provider"
{listed}
[[turn]]
when = {{ input_contains = "Do the work." }}
repeat = true
steps = [{{ fail = "run", detail = "This turn failed." }}]
"#
    );
    let w = delegated_world(&primary, &[&failing]).await;
    w.until("the leaf starts its second connection", |s| {
        s.agents().any(|a| a.name == "Leaf" && a.leases.len() >= 2)
    })
    .await;
    let s = w.state();
    let leases = leases(&s, role_id(&s, "Leaf"));
    assert_eq!(leases[0].grant.chosen, Chosen::List { entry: 0 });
    assert!(matches!(leases[0].state, LeaseState::Failed(_)));
    assert_eq!(leases[1].grant.model.0, "small");
    assert_eq!(
        leases[1].grant.chosen,
        Chosen::Delegated {
            target: Tier::Small,
            actual: Tier::Small,
            past_list: true,
        }
    );
    w.until("the replacement reports", |s| reported(s, "Leaf work"))
        .await;
    w.finish().await;
}

const HAIKU: &str = r#"
[[model]]
model = "haiku"
tier = "small"
context_window = 200000
efforts = ["low"]
price = { input = 3.0, output = 3.0 }
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_subagents_fixed_every_agent_runs_on_the_picked_model_and_without_it_the_router_chooses()
 {
    use x100_core::run::Chosen;

    let turns = leaf_model(r#"model = "mid-cheap", effort = "low""#)
        .replace("Pick the top model", "Pick Haiku");
    let script = format!("{DELEGATED_TIERS}{HAIKU}{turns}");
    for fix_subagents in [true, false] {
        let w = World::new(Setup::new(&script)).await;
        w.orch
            .send_chat_with(
                w.project,
                "Pick Haiku".into(),
                vec![],
                None,
                Some(x100_core::message::ChatPick {
                    model: Some(ModelName("haiku".into())),
                    effort: None,
                    fix_subagents,
                }),
            )
            .await
            .unwrap();
        w.settle().await;
        w.send("Try tier routing").await;
        w.until("leaf work is reported", |s| reported(s, "Leaf work"))
            .await;
        let s = w.state();
        let first = |role: &str| {
            let d = &leases(&s, role_id(&s, role))[0].grant;
            (d.model.0.clone(), d.effort, d.chosen)
        };
        let project_lead = leases(&s, s.project().unwrap().lead)[0].grant.clone();
        assert_eq!(
            (project_lead.model.0.as_str(), project_lead.chosen),
            ("haiku", Chosen::Pick),
            "the project lead runs on its pick either way"
        );
        if fix_subagents {
            assert_eq!(
                first("Manager"),
                ("haiku".into(), Effort::Low, Chosen::Fixed)
            );
            assert_eq!(first("Leaf"), ("haiku".into(), Effort::Low, Chosen::Fixed));
            assert!(
                s.leases().all(|d| d.grant.model.0 == "haiku"),
                "no connection of the project ran on another model"
            );
        } else {
            assert!(matches!(
                first("Manager"),
                (model, Effort::High, Chosen::Delegated { .. }) if model == "small"
            ));
            assert_eq!(
                first("Leaf"),
                ("mid-cheap".into(), Effort::Low, Chosen::List { entry: 0 })
            );
        }
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_held_to_a_picked_model_no_allowed_harness_offers_waits_and_says_why() {
    let other = format!("[harness]\nname = \"other\"\n{HAIKU}{DELEGATED_TURNS}");
    let primary = format!("{DELEGATED_TIERS}{DELEGATED_TURNS}");
    let mut setup = Setup::new(&primary);
    let providers = [other.as_str()];
    setup.providers = &providers;
    let w = World::new(setup).await;
    w.orch
        .send_chat_with(
            w.project,
            "Pick the top model".into(),
            vec![],
            None,
            Some(x100_core::message::ChatPick {
                model: Some(ModelName("haiku".into())),
                effort: None,
                fix_subagents: true,
            }),
        )
        .await
        .unwrap();
    w.settle().await;
    let ran = w.state().leases().count();
    let disallow = SettingChange::Allow {
        harness: w.harnesses[1],
        allowed: false,
    };
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(disallow))
        .unwrap();
    w.send("Try tier routing").await;
    w.until("the project lead waits, naming the pick", |s| {
        waiting_for_room(s, s.project().unwrap().lead)
            .is_some_and(|why| why == [Incompatible::PickNotOffered(ModelName("haiku".into()))])
    })
    .await;
    let s = w.state();
    assert_eq!(
        s.leases().count(),
        ran,
        "no connection started on another model"
    );
    assert!(s.leases().all(|d| d.grant.model.0 == "haiku"));
    w.finish().await;
}
