mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::AgentId;
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::ledger::BudgetReached;
use x100_core::message::Route;
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{
    EndReason, Incompatible, Lease, LeaseEvent, LeaseStart, LeaseState, NextTask, RetireReason,
    Unfit,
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
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "flaky-" }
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { team_leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "max" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "As named.", attachments = [] } }, effort = "{{input:Level}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed to Dev." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Next: " }
repeat = true
steps = [
  { call = { delegate = { to = { child = "{{pack:Team lead Dev}}" }, task = { new = { title = "{{input:Next}}", ask = "As named.", attachments = [] } }, effort = "{{input:Level}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed to Dev." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Team: " }
steps = [
  { call = { form_team = { team_leads = [
      { role = "Tech", charter = "Tech.", effort = { min = "low", max = "max" }, budget = 1000000 },
      { role = "Product", charter = "Product.", effort = { min = "low", max = "max" }, budget = 5000000 },
    ] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "costly-a", ask = "a", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Team formed." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Both: " }
steps = [
  { call = { delegate = { to = { child = "{{pack:Team lead Tech}}" }, task = { new = { title = "costly-b", ask = "b", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{pack:Team lead Product}}" }, task = { new = { title = "spec-b", ask = "b", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

# Anything else the project lead is told, such as an agent waiting for a connection, it notes.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n" }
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
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Half of the big job is done.", done = 50 } } } },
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
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]
"#;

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

#[tokio::test(flavor = "multi_thread")]
async fn a_task_arriving_while_a_connections_warm_on_another_gets_a_connection_of_its_own() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    say(&w, "Next: mid-second\nLevel: low").await;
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
        LeaseState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(ds[1].grant.why, LeaseStart::Resumed { from: ds[0].lease });
    for d in &ds {
        assert_eq!(of(d), (on(&w, 0, "cheap"), Effort::Low), "the cheapest");
        assert_eq!(d.turns, 1);
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_carry_granted_but_never_carried_out_resumes_the_same_session_after_a_crash() {
    let mut w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    let dev = agent(&w.state(), "Dev");
    let mut held = w.orch.hold_starts_after_grant(Some(dev));
    say(&w, "Next: mid-second\nLevel: low").await;
    let (carry, from) = loop {
        let lease = tokio::time::timeout(WAIT, held.recv())
            .await
            .expect("a start is granted")
            .expect("the hook reports it");
        if let LeaseStart::Resumed { from } = w.state().lease(lease).unwrap().grant.why {
            break (lease, from);
        }
    };

    w.crash().await;
    w.until("the second task is done", |s| done(s, "mid-second"))
        .await;
    w.settle().await;

    let s = w.state();
    assert_eq!(
        format!("{:?}", s.lease(carry).unwrap().state),
        "Ended(Rewound)"
    );
    let again = Lease {
        run: carry.run,
        generation: carry.generation + 1,
    };
    assert_eq!(
        s.lease(again).map(|d| d.grant.why.clone()),
        Some(LeaseStart::Resumed { from }),
        "the carry is granted again for the same reason"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_arriving_after_the_warm_period_gets_a_new_connection() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    w.clock_to(START + Duration::from_secs(600)).await;
    let dev = agent(&w.state(), "Dev");
    w.until("the warm connection is retired", |s| {
        leases(s, dev)[0].state == LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    })
    .await;
    say(&w, "Next: second\nLevel: low").await;
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    let s = w.state();
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 2, "a new connection for the second task");
    assert_eq!(of(ds[1]), (on(&w, 0, "cheap"), Effort::Low));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_whose_warm_period_ended_before_the_project_heard_its_turn_end_is_retired() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    let dev = agent(&w.state(), "Dev");
    let release = w.orch.hold_turn_end_notices_of(move |a| a == dev);
    say(&w, "Next: second\nLevel: low").await;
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

#[tokio::test(flavor = "multi_thread")]
async fn one_needing_more_effort_than_the_warm_connection_has_gets_a_new_connection() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: first\nLevel: low").await;
    w.until("the first task is done", |s| done(s, "first"))
        .await;
    w.settle().await;
    say(&w, "Next: second\nLevel: max").await;
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    let s = w.state();
    let ds = leases(&s, agent(&s, "Dev"));
    assert_eq!(ds.len(), 2);
    assert_eq!(
        ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::Unfit(
            Unfit::EffortChanged
        )))
    );
    assert_eq!(of(ds[1]), (on(&w, 1, "dear"), Effort::Max));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_past_the_share_when_its_task_ends_stays_warm_and_its_successor_has_what_it_needed()
 {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Start: big-one\nLevel: low").await;
    w.until("the big task is done", |s| done(s, "big-one"))
        .await;
    w.settle().await;
    let dev = agent(&w.state(), "Dev");
    assert_eq!(leases(&w.state(), dev)[0].state, LeaseState::Warm);
    say(&w, "Next: second\nLevel: low").await;
    w.until("the second task is done", |s| done(s, "second"))
        .await;
    let s = w.state();
    let ds = leases(&s, dev);
    assert_eq!(ds.len(), 2);
    let first = ds[0].lease;
    assert!(
        w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Lease { lease, event: LeaseEvent::Compacted } if *lease == first
        )),
        "the full connection compacted before its conversation went on"
    );
    assert_eq!(
        ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(ds[1].grant.why, LeaseStart::Resumed { from: first });
    let pack = w
        .start_pack(ds[1].lease)
        .expect("the new connection's start pack");
    assert!(pack.contains("YOUR RECENT TASKS"), "{pack}");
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
    let dev = |s: &ProjectState| s.agents().find(|a| a.role == "Dev").map(|a| a.id);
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

#[tokio::test(flavor = "multi_thread")]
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

#[tokio::test(flavor = "multi_thread")]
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
    w.settle().await;
    let s = w.state();
    let lead = s.project().unwrap().lead;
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

#[tokio::test(flavor = "multi_thread")]
async fn changing_a_range_changes_the_next_decision() {
    let (w, dev) = waiting_for_max().await;
    let range = EffortRange::new(Effort::Low, Effort::High).unwrap();
    w.orch.set_effort(w.project, dev, range).await.unwrap();
    w.until("the task is done", |s| done(s, "first")).await;
    let s = w.state();
    assert_eq!(of(leases(&s, dev)[0]), (on(&w, 0, "cheap"), Effort::High));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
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

#[tokio::test(flavor = "multi_thread")]
async fn a_team_lead_at_its_budget_starts_nothing_while_other_team_leads_carry_on() {
    let w = world(None, Money::from_dollars(50)).await;
    w.send("Team: Tech and Product").await;
    w.until("Tech's first task is done", |s| done(s, "costly-a"))
        .await;
    w.settle().await;
    let s = w.state();
    let (lead, tech, product) = (
        s.project().unwrap().lead,
        agent(&s, "Tech"),
        agent(&s, "Product"),
    );
    let log = w.log();
    assert!(log.iter().any(|e| matches!(
        &e.event,
        ProjectEvent::BudgetReached(BudgetReached::TeamLead(l)) if *l == tech
    )));
    assert!(log.iter().any(|e| matches!(&e.event,
        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::BudgetReached { team_lead }, .. } }
            if *agent == lead && *team_lead == tech)), "the project lead is told");

    say(&w, "Both: one each").await;
    w.until("Product's task is done", |s| done(s, "spec-b"))
        .await;
    w.until("Tech waits for a connection", |s| {
        waiting_for_room(s, tech).is_some()
    })
    .await;
    let s = w.state();
    assert_eq!(
        waiting_for_room(&s, tech).unwrap(),
        vec![Incompatible::Budget(BudgetReached::TeamLead(tech))]
    );
    assert_eq!(
        leases(&s, tech).iter().map(|d| d.turns).sum::<u32>(),
        1,
        "no second turn"
    );
    assert!(!leases(&s, product).is_empty());

    w.orch
        .set_budget(w.project, tech, Money::from_dollars(4))
        .await
        .unwrap();
    w.until("Tech's second task is done", |s| done(s, "costly-b"))
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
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
    say(&w, "Next: more\nLevel: low").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(s.leases().count(), before, "nothing new starts");
    assert_eq!(
        waiting_for_room(&s, lead).unwrap(),
        vec![Incompatible::Budget(BudgetReached::Project)]
    );
    let notices: Vec<_> = s
        .messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert!(
        notices.iter().any(|b| b.contains("has reached its budget")),
        "the daemon posts the notice in the chat: {notices:?}"
    );
    assert_eq!(
        w.log()
            .iter()
            .filter(|e| matches!(e.event, ProjectEvent::BudgetReached(BudgetReached::Project)))
            .count(),
        1
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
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
    say(&w, "Next: during\nLevel: low").await;
    w.until("the task is done", |s| done(s, "during")).await;
    w.settle().await;
    let s = w.state();
    let last = leases(&s, dev).last().map(|d| of(d).0).unwrap();
    assert_eq!(last, on(&w, 1, "dear"));

    w.clock_to(cooling.cool_off.until + Duration::from_secs(600))
        .await;
    assert!(w.daemon.with_state(|d| d.cooling_off(&cheap).is_none()));
    w.settle().await;
    say(&w, "Next: after\nLevel: low").await;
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Pick the top model" }
steps = [{ text = "Ready." }]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Try tier routing" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Manager", charter = "Manages.", effort = { min = "high", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Manager}}" }, task = { new = { title = "Manages", ask = "Start the leaf.", attachments = [] } }, effort = "high" } }, save = "lead" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Manager." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Manager\n", input_contains = "Start the leaf." }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Leaf", charter = "Works." } }, task = { new = { title = "Leaf work", ask = "Do the work.", attachments = [] } }, effort = "low" } }, save = "leaf" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Leaf." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Leaf\n", input_contains = "Do the work." }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn delegated_models_follow_the_actual_parent_tier_and_new_leaves_can_run_at_low() {
    let script = format!("{DELEGATED_TIERS}{DELEGATED_TURNS}");
    let w = delegated_world(&script, &[]).await;
    w.until("leaf work is reported", |s| reported(s, "Leaf work"))
        .await;
    let s = w.state();
    for title in ["Manages", "Leaf work"] {
        let task = s.tasks().find(|t| t.task.title == title).unwrap();
        assert_eq!(
            task.state.assignment().unwrap().parent_tier,
            Some(x100_core::harness::Tier::Top)
        );
    }
    let team_lead = &leases(&s, role_id(&s, "Manager"))[0];
    assert_eq!(team_lead.grant.model.0, "parent-top");
    assert_eq!(team_lead.grant.effort, Effort::High);
    let leaf = &leases(&s, role_id(&s, "Leaf"))[0];
    assert_eq!(leaf.grant.model.0, "mid-cheap");
    assert_eq!(leaf.grant.effort, Effort::Low);
    let pack = w.start_pack(team_lead.lease).unwrap();
    assert!(pack.contains("Your connection uses `parent-top` on the Top tier."));
    assert!(
        pack.contains("for child managers. The automatic target for your leaf workers is Mid.")
    );
    assert!(pack.contains("architecture, security, concurrency or merge"));
    assert!(pack.contains("Opus for managers and Sonnet for leaves"));
    assert!(pack.contains("other allowed harnesses so the task can fail over"));
    assert!(
        !w.start_pack(leaf.lease)
            .unwrap()
            .contains("Aim for your tier")
    );
    w.finish().await;
}

async fn delegated_world(script: &str, providers: &[&str]) -> World {
    let mut setup = Setup::new(script);
    setup.providers = providers;
    let w = World::new(setup).await;
    w.orch
        .send_chat_with(
            w.project,
            "Pick the top model".into(),
            vec![],
            None,
            Some(x100_core::message::ChatPick {
                model: Some(ModelName("parent-top".into())),
                effort: Some(Effort::High),
                fix_subagents: false,
            }),
        )
        .await
        .unwrap();
    w.settle().await;
    w.send("Try tier routing").await;
    w
}

fn role_id(s: &ProjectState, role: &str) -> AgentId {
    s.agents().find(|a| a.role == role).unwrap().id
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

#[tokio::test(flavor = "multi_thread")]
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
    let leaf = &leases(&s, role_id(&s, "Leaf"))[0].grant;
    assert_eq!(leaf.harness, harness_id(1));
    assert_eq!(leaf.model.0, "mid-one");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn delegated_tiers_step_down_before_stepping_up() {
    use x100_core::harness::Tier;
    use x100_core::run::Chosen;

    for (small_effort, actual, model) in [
        (r#""low""#, Tier::Small, "small"),
        (r#""max""#, Tier::Top, "parent-top"),
    ] {
        let top = tier_model("parent-top", "top", r#""high""#, 1);
        let small = tier_model("small", "small", small_effort, 9);
        let script = format!("[harness]\nname = \"fallback\"\n{top}{small}{DELEGATED_TURNS}");
        let w = delegated_world(&script, &[]).await;
        w.until("leaf work is reported", |s| reported(s, "Leaf work"))
            .await;
        let s = w.state();
        let leaf = &leases(&s, role_id(&s, "Leaf"))[0].grant;
        assert_eq!(leaf.model.0, model);
        assert_eq!(
            leaf.chosen,
            Chosen::Delegated {
                target: Tier::Mid,
                actual,
                past_list: false,
            }
        );
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exhausted_list_tries_the_preferred_tier_before_retrying_a_failed_entry() {
    use x100_core::harness::Tier;
    use x100_core::run::Chosen;

    let turns = DELEGATED_TURNS.replace(
        r#"effort = "low" } }, save = "leaf""#,
        r#"effort = "low", models = [{ model = "listed", effort = "low" }] } }, save = "leaf""#,
    );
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
        s.agents().any(|a| a.role == "Leaf" && a.leases.len() >= 2)
    })
    .await;
    let s = w.state();
    let leases = leases(&s, role_id(&s, "Leaf"));
    assert_eq!(leases[0].grant.chosen, Chosen::List { entry: 0 });
    assert!(matches!(leases[0].state, LeaseState::Failed(_)));
    assert_eq!(leases[1].grant.model.0, "mid-cheap");
    assert_eq!(
        leases[1].grant.chosen,
        Chosen::Delegated {
            target: Tier::Mid,
            actual: Tier::Mid,
            past_list: true,
        }
    );
    w.until("the replacement reports", |s| reported(s, "Leaf work"))
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leafs_next_task_runs_on_its_own_preferred_tier() {
    let turns = DELEGATED_TURNS.replace(
        r#"effort = "low" } }, save = "leaf""#,
        r#"effort = "low", models = [{ model = "small", effort = "low" }] } }, save = "leaf""#,
    );
    let script = format!(
        r#"{DELEGATED_TIERS}{turns}
[[turn]]
when = {{ start_pack_contains = "ROLE: Manager\n", input_contains = "A report on Leaf work" }}
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{input:From}}}}" }}, task = {{ new = {{ title = "Leaf follow-up", ask = "Do the work.", attachments = [] }} }}, effort = "low" }} }}, save = "leaf" }},
  {{ call = {{ wait = {{ task = "{{{{input:Current task}}}}", progress = {{ note = "Waiting on the follow-up." }} }} }} }},
]
"#
    ).replace(
        r#"when = { start_pack_contains = "ROLE: Leaf\n", input_contains = "Do the work." }"#,
        "when = { start_pack_contains = \"ROLE: Leaf\\n\", input_contains = \"Do the work.\" }\nrepeat = true",
    );
    let w = delegated_world(&script, &[]).await;
    w.until("leaf follow-up is reported", |s| {
        reported(s, "Leaf follow-up")
    })
    .await;
    let s = w.state();
    let leases = leases(&s, role_id(&s, "Leaf"));
    assert_eq!(leases[0].grant.model.0, "small");
    assert_eq!(
        leases[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::Unfit(
            Unfit::PreferredModel
        )))
    );
    assert!(!matches!(leases[1].grant.why, LeaseStart::Resumed { .. }));
    assert_eq!(leases[1].grant.model.0, "mid-cheap");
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

#[tokio::test(flavor = "multi_thread")]
async fn with_subagents_fixed_every_agent_runs_on_the_picked_model_and_without_it_the_router_chooses()
 {
    use x100_core::run::Chosen;

    let turns = DELEGATED_TURNS
        .replace(
            r#"effort = "low" } }, save = "leaf""#,
            r#"effort = "low", models = [{ model = "mid-cheap", effort = "low" }] } }, save = "leaf""#,
        )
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

#[tokio::test(flavor = "multi_thread")]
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
