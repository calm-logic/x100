mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::run::{Incompatible, LeaseState};
use x100_core::settings::DaemonSettings;
use x100_core::task::TaskState;

const LOGIN: &str = "/home/builder/.claude";
const MINUTE: Duration = Duration::from_secs(60);

const HEADER: &str = r#"
[harness]
name = "fake-login"

[[model]]
model = "fake"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }
"#;

fn millis(at: x100_core::time::Timestamp) -> String {
    at.as_millis().to_string()
}

fn one_slot(script: &str, serial: bool) -> Setup<'_> {
    const LOGINS: &[(usize, &str)] = &[(0, LOGIN)];
    let mut setup = Setup::new(script);
    setup.logins = LOGINS;
    setup.serial = serial;
    setup.settings = DaemonSettings {
        terminal_connections_per_login: 1,
        ..setup.settings
    };
    setup
}

async fn brief_on_a_low_pick(w: &World, body: &str) -> x100_core::id::TaskId {
    let range = EffortRange::new(Effort::Medium, Effort::High).unwrap();
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::Agent {
                agent: w.lead,
                event: AgentEvent::EffortSet(range),
            },
        )
        .unwrap();
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::ChatPickSet(Some(x100_core::message::ChatPick {
                model: None,
                effort: Some(Effort::Low),
                fix_subagents: false,
            })),
        )
        .unwrap();
    w.send(body).await
}

fn queued(s: &ProjectState, agent: AgentId) -> bool {
    matches!(
        &s.agent(agent).unwrap().state,
        AgentState::Waiting(Waiting::ForRoom(why))
            if why.iter().any(|w| matches!(w, Incompatible::LoginFull { .. }))
    )
}

fn said(s: &ProjectState, body: &str) -> bool {
    s.messages().any(|m| m.message.body == body)
}

fn leads_efforts(s: &ProjectState, lead: AgentId) -> Vec<Effort> {
    s.agent(lead)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .map(|d| d.grant.effort)
        .collect()
}

fn queued_script(gate: &std::path::Path) -> String {
    let at = millis(START + MINUTE);
    let far = millis(START + 30 * 24 * HOUR);
    let turns = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: build" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Dev", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { schedule = { when = { once = { at = @AT@ } }, does = { delegate = { to = "{{team.Dev}}", title = "build", ask = "Build it.", effort = "low" } } } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Dev builds it." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Dev needs a look." }
steps = [{ call = { post = { to = "lead", text = "Looked at what Dev asked.", attachments = [] } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Build it." }
steps = [
  { call = { post = { to = "{{input:Task}}", text = "Dev needs a look." } } },
  { run = "until [ -e '@GATE@' ]; do sleep 0.02; done" },
  { call = { schedule = { when = { once = { at = @FAR@ } }, does = { wake = { agent = "{{pack:Your id}}", note = "Carry on." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Built half; the rest later.", done = 50 } } } },
]
"#
    .replace("@AT@", &at)
    .replace("@FAR@", &far)
    .replace("@GATE@", &gate.to_string_lossy());
    format!("{HEADER}{turns}")
}

async fn lead_queued_behind_dev(script: &str, go: &std::path::Path) -> (World, AgentId) {
    let w = World::new(one_slot(script, false)).await;
    brief_on_a_low_pick(&w, "Start: build").await;
    w.until("Dev's work is scheduled", |s| {
        s.jobs().any(|j| {
            matches!(j.job.does, x100_core::job::ProjectJob::Delegate { .. })
                && !matches!(j.state, x100_core::job::JobState::Done)
        }) && s.leases().all(|d| d.state != LeaseState::Running)
    })
    .await;
    w.settle().await;
    w.clock_to(START + MINUTE).await;
    let lead = w.lead;
    w.until("the project lead's turn is queued on the full login", |s| {
        queued(s, lead)
    })
    .await;
    let dev = agent(&w.state(), "Dev");
    std::fs::write(go, "").unwrap();
    w.until("Dev's turn has ended in a wait", |s| {
        let a = s.agent(dev).unwrap();
        !a.waits.is_empty()
            && a.leases
                .iter()
                .all(|d| !matches!(s.lease(*d).unwrap().state, LeaseState::Running))
    })
    .await;
    (w, dev)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_queued_on_a_full_login_starts_once_the_connection_holding_it_ends() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = queued_script(&go);
    let (w, _dev) = lead_queued_behind_dev(&script, &go).await;
    w.clock_to(START + MINUTE + 2 * HOUR).await;
    w.until("the project lead's queued turn has run", |s| {
        said(s, "Looked at what Dev asked.")
    })
    .await;
    let s = w.state();
    assert_eq!(
        leads_efforts(&s, w.lead).last(),
        Some(&Effort::Low),
        "on the builder's pick"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_queued_on_a_full_login_starts_once_the_connection_holding_it_goes_warm() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = queued_script(&go);
    let (w, dev) = lead_queued_behind_dev(&script, &go).await;
    w.until("the project lead's queued turn has run", |s| {
        said(s, "Looked at what Dev asked.")
    })
    .await;
    let s = w.state();
    let devs = &s.agent(dev).unwrap().leases;
    assert_eq!(
        s.lease(devs[0]).unwrap().state,
        LeaseState::Ended(x100_core::run::EndReason::Retired(
            x100_core::run::RetireReason::SlotNeeded
        )),
        "Dev's warm connection gave the project lead its room"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_that_runs_out_starts_the_agents_turn() {
    let deadline = millis(START + HOUR);
    let far = millis(START + 30 * 24 * HOUR);
    let turns = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: wait" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Dev", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "build", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "build" },
  { call = { wait = { deadline = @DEADLINE@, task = "{{input:Current task}}", progress = { note = "Dev builds it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "ran out" }
steps = [
  { call = { post = { to = "lead", text = "Dev is slow; I stopped waiting.", attachments = [] } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Dev still builds it." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Build it." }
steps = [
  { call = { schedule = { when = { once = { at = @FAR@ } }, does = { wake = { agent = "{{pack:Your id}}", note = "Carry on." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Built half; the rest later.", done = 50 } } } },
]
"#
    .replace("@DEADLINE@", &deadline)
    .replace("@FAR@", &far);
    let script = format!("{HEADER}{turns}");
    let w = World::new(one_slot(&script, true)).await;
    let brief = brief_on_a_low_pick(&w, "Start: wait").await;
    w.settle().await;
    let lead = w.lead;
    let s = w.state();
    assert!(
        !s.agent(lead).unwrap().waits.is_empty(),
        "the project lead waits on Dev"
    );
    assert!(
        s.agent(lead)
            .unwrap()
            .leases
            .iter()
            .all(|d| !s.lease(*d).unwrap().state.is_live()),
        "Dev took the project lead's room on the login"
    );
    w.clock_to(START + HOUR).await;
    w.until(
        "the project lead's turn after its wait ran out has run",
        |s| !matches!(s.task(brief).unwrap().state, TaskState::InProgress(_)),
    )
    .await;
    let s = w.state();
    assert!(said(&s, "Dev is slow; I stopped waiting."));
    assert_eq!(
        leads_efforts(&s, lead).last(),
        Some(&Effort::Low),
        "on the builder's pick"
    );
    w.finish().await;
}
