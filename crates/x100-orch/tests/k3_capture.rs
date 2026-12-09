mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use x100_core::comment::Target;
use x100_core::event::Seq;
use x100_core::run::{LeaseState, RunPurpose};
use x100_core::thread::{InputKind, ItemBody, ReadState};
use x100_core::tool::ToolCall;

fn steer_script(flag: &Path) -> String {
    let flag = flag.display();
    format!(
        r##"
[harness]
name = "fake-steer"
supports = {{ holds_calls = true }}

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Start: confirmed" }}
steps = [
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ run = "while [ ! -f '{flag}' ]; do sleep 0.05; done" }},
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ text = "Confirmed steer handled." }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Start: crash-steer" }}
steps = [
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ run = "while [ ! -f '{flag}' ]; do sleep 0.05; done" }},
  {{ crash = 7 }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Start: delegate-run" }}
steps = [
  {{ call = {{ form_team = {{ team_leads = [{{ role = "Worker", charter = "Do work.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Worker}}}}" }}, task = {{ new = {{ title = "Child work", ask = "Finish it.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ text = "Delegated." }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Worker\n" }}
steps = [
  {{ text = "Worker finished." }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"##
    )
}

async fn tool_result_arrives(w: &World) {
    let started = std::time::Instant::now();
    while !w
        .store
        .threads
        .read_agent(w.lead, None, 1_000)
        .unwrap()
        .iter()
        .any(|(_, i)| matches!(i.body, ItemBody::ToolResult { .. }))
    {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "tool result arrived"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn steer_starts_unread_flips_read_on_confirmation_and_turn_one_logs_initial_context() {
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("go.flag");
    let script = steer_script(&flag);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    let task = w.send("Start: confirmed").await;
    tool_result_arrives(&w).await;

    w.orch
        .comment(
            w.project,
            Target::Task(task),
            "STEER-CONFIRM-MARKER: change direction now".into(),
            None,
            None,
        )
        .await
        .unwrap();
    std::fs::write(&flag, "go").unwrap();
    w.settle().await;

    let items = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
    assert!(
        items.iter().any(|(_, i)| matches!(
            &i.body,
            ItemBody::Input {
                kind: InputKind::InitialContext,
                text,
                ..
            } if !text.is_empty()
        )),
        "turn 1 must log initial_context"
    );
    let steers: Vec<_> = items
        .iter()
        .filter(|(_, i)| {
            matches!(
                &i.body,
                ItemBody::Input {
                    kind: InputKind::Steer,
                    text,
                    ..
                } if text.contains("STEER-CONFIRM-MARKER")
            )
        })
        .collect();
    assert_eq!(steers.len(), 1, "steer must be logged once: {items:#?}");
    assert_eq!(
        steers[0].1.read_state,
        Some(ReadState::Read),
        "confirmed steer must flip to Read"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unconfirmed_steer_stays_unread_when_turn_crashes_mid_tool_call() {
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("go.flag");
    let script = steer_script(&flag);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    let task = w.send("Start: crash-steer").await;
    tool_result_arrives(&w).await;

    w.orch
        .comment(
            w.project,
            Target::Task(task),
            "STEER-CRASH-MARKER: do not mark read".into(),
            None,
            None,
        )
        .await
        .unwrap();
    let (lease, token) = {
        let eps = w.endpoints.lock().unwrap();
        let (id, ep) = eps.iter().next().expect("connection endpoint");
        (*id, ep.token.clone())
    };
    let reply = w
        .desk
        .call(
            lease,
            &token,
            ToolCall::ReadLog {
                from: Seq(1),
                to: Some(Seq(5)),
            },
        )
        .await
        .expect("desk call succeeded with steer attached");
    assert!(
        reply.contains("STEER-CRASH-MARKER"),
        "desk reply must carry steer: {reply}"
    );
    let before_crash = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
    assert!(
        before_crash.iter().any(|(_, i)| {
            i.lease == Some(lease)
                && i.read_state == Some(ReadState::Unread)
                && matches!(
                    &i.body,
                    ItemBody::Input {
                        kind: InputKind::Steer,
                        text,
                        ..
                    } if text.contains("STEER-CRASH-MARKER")
                )
        }),
        "steer must start Unread before confirmation"
    );

    std::fs::write(&flag, "go").unwrap();
    w.until("first connection failed with process exit", |s| {
        s.lease(lease)
            .is_some_and(|d| matches!(d.state, LeaseState::Failed(_)))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let items = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
    let steers: Vec<_> = items
        .iter()
        .filter(|(_, i)| {
            i.lease == Some(lease)
                && matches!(
                    &i.body,
                    ItemBody::Input {
                        kind: InputKind::Steer,
                        text,
                        ..
                    } if text.contains("STEER-CRASH-MARKER")
                )
        })
        .collect();
    assert_eq!(
        steers.len(),
        1,
        "steer must be logged before delivery: {items:#?}"
    );
    assert_eq!(
        steers[0].1.read_state,
        Some(ReadState::Unread),
        "unconfirmed steer must remain Unread after crash"
    );
    assert!(
        items
            .iter()
            .any(|(_, i)| { i.lease == Some(lease) && matches!(i.body, ItemBody::Error { .. }) }),
        "failure must record Error item"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn delegation_records_parent_run_on_assignment_and_lead_uses_lead_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let script = steer_script(&dir.path().join("unused"));
    let w = World::new(Setup::new(&script)).await;
    w.send("Start: delegate-run").await;
    w.until("worker connection started", |s| {
        s.agents()
            .find(|a| a.role == "Worker")
            .and_then(|a| a.leases.first())
            .is_some()
    })
    .await;
    w.settle().await;
    let s = w.state();
    let lead_lease = s
        .leases()
        .find(|d| d.run.agent == w.lead)
        .expect("project lead connection");
    assert_eq!(lead_lease.run.purpose, RunPurpose::Lead);
    let task = s
        .tasks()
        .find(|t| t.task.title == "Child work")
        .expect("delegated task");
    let assignment = task.state.assignment().expect("assignment");
    assert_eq!(assignment.parent_run, Some(lead_lease.lease.run));
    let worker = s.agents().find(|a| a.role == "Worker").unwrap().id;
    let worker_lease = s
        .leases()
        .find(|d| d.run.agent == worker)
        .expect("worker connection");
    assert_eq!(worker_lease.run.purpose, RunPurpose::Work);
    assert_eq!(worker_lease.run.parent, Some(lead_lease.lease.run));
    assert_ne!(worker_lease.lease.run, lead_lease.lease.run);
    w.finish().await;
}

const REPLAYING_RESUME: &str = r#"
[harness]
name = "fake-resume"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1 }

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Start: ", resumed = false }
steps = [
  { text = "FIRST-LEASE-ANSWER", source = "claude:s:text:u-1" },
  { usage = { input = 1000, output = 100 }, source = "claude:s:usage:msg_1" },
  { call = { form_team = { team_leads = [{ role = "Dev", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Report on: ", resumed = true }
repeat = true
steps = [
  { text = "FIRST-LEASE-ANSWER", source = "claude:s:text:u-1" },
  { usage = { input = 1000, output = 100 }, source = "claude:s:usage:msg_1" },
  { usage = { input = 100, output = 50 }, source = "claude:s:usage:msg_2" },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built." } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Dev\n" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_session_replayed_from_its_top_is_stored_and_charged_once() {
    use x100_core::event::DaemonEvent;
    use x100_core::party::Actor;
    use x100_core::run::LeaseStart;
    use x100_core::task::TaskState;

    let w = World::new(Setup::new(REPLAYING_RESUME)).await;
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();
    w.send("Start: first").await;
    w.until("the first task is done", |s| {
        s.tasks()
            .any(|t| t.task.title == "first" && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;

    let s = w.state();
    let project_lead = s.agent(w.lead).unwrap();
    let leases: Vec<_> = project_lead
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .collect();
    assert_eq!(leases.len(), 2, "the project lead was evicted and resumed");
    assert_eq!(
        leases[1].grant.why,
        LeaseStart::Resumed {
            from: leases[0].lease
        }
    );
    assert_eq!(
        project_lead.spent.usage.input, 1100,
        "the replayed request is not charged again"
    );
    let items = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
    let answers = items
        .iter()
        .filter(|(_, i)| matches!(&i.body, ItemBody::Text { text } if text == "FIRST-LEASE-ANSWER"))
        .count();
    assert_eq!(answers, 1, "the replayed answer is stored once: {items:#?}");
    let usages = items
        .iter()
        .filter(|(_, i)| matches!(i.body, ItemBody::Usage { .. }))
        .count();
    assert_eq!(usages, 2, "two requests, two usage items");
    assert_eq!(leases[1].spent.usage.input, 100);
    w.finish().await;
}
