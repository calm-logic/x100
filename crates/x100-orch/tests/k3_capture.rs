mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use x100_core::comment::Target;
use x100_core::driver::{DriverState, RunPurpose};
use x100_core::event::Seq;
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
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Start: confirmed" }}
steps = [
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ run = "while [ ! -f '{flag}' ]; do sleep 0.05; done" }},
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ text = "Confirmed steer handled." }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Start: crash-steer" }}
steps = [
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ run = "while [ ! -f '{flag}' ]; do sleep 0.05; done" }},
  {{ crash = 7 }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Start: delegate-run" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Worker", charter = "Do work.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Worker}}}}" }}, task = {{ new = {{ title = "Child work", ask = "Finish it.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ text = "Delegated." }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Worker\n" }}
steps = [
  {{ text = "Worker finished." }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"##
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn steer_starts_unread_flips_read_on_confirmation_and_turn_one_logs_initial_context() {
    let dir = tempfile::tempdir().unwrap();
    let flag = dir.path().join("go.flag");
    let script = steer_script(&flag);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    let mut follow = w.store.threads.follow_agent(w.ceo, None).unwrap();
    let task = w.send("Start: confirmed").await;
    while let Some((_, item)) = tokio::time::timeout(Duration::from_secs(10), follow.recv())
        .await
        .expect("tool result arrived")
    {
        if matches!(item.body, ItemBody::ToolResult { .. }) {
            break;
        }
    }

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

    let items = w.store.threads.read_agent(w.ceo, None, 1_000).unwrap();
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
    let mut follow = w.store.threads.follow_agent(w.ceo, None).unwrap();
    let task = w.send("Start: crash-steer").await;
    while let Some((_, item)) = tokio::time::timeout(Duration::from_secs(10), follow.recv())
        .await
        .expect("tool result arrived")
    {
        if matches!(item.body, ItemBody::ToolResult { .. }) {
            break;
        }
    }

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
    let (driver_id, token) = {
        let eps = w.endpoints.lock().unwrap();
        let (id, ep) = eps.iter().next().expect("driver endpoint");
        (*id, ep.token.clone())
    };
    let reply = w
        .desk
        .call(
            driver_id,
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
    let before_crash = w.store.threads.read_agent(w.ceo, None, 1_000).unwrap();
    assert!(
        before_crash.iter().any(|(_, i)| {
            i.driver_id == Some(driver_id)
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
    w.until("first driver failed with process exit", |s| {
        s.drivers()
            .any(|d| d.driver.agent == w.ceo && matches!(d.state, DriverState::Failed(_)))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let items = w.store.threads.read_agent(w.ceo, None, 1_000).unwrap();
    let failed_driver = w
        .state()
        .drivers()
        .find(|d| d.driver.agent == w.ceo && matches!(d.state, DriverState::Failed(_)))
        .unwrap()
        .driver
        .id;
    let steers: Vec<_> = items
        .iter()
        .filter(|(_, i)| {
            i.driver_id == Some(failed_driver)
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
        items.iter().any(|(_, i)| {
            i.driver_id == Some(failed_driver) && matches!(i.body, ItemBody::Error { .. })
        }),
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
    w.until("worker driver started", |s| {
        s.agents()
            .find(|a| a.role == "Worker")
            .and_then(|a| a.drivers.first())
            .is_some()
    })
    .await;
    w.settle().await;
    let s = w.state();
    let ceo_driver = s
        .drivers()
        .find(|d| d.driver.agent == w.ceo)
        .expect("ceo driver");
    assert_eq!(ceo_driver.driver.purpose, RunPurpose::Lead);
    let task = s
        .tasks()
        .find(|t| t.task.title == "Child work")
        .expect("delegated task");
    let assignment = task.state.assignment().expect("assignment");
    assert_eq!(assignment.parent_run, Some(ceo_driver.driver.run));
    let worker = s.agents().find(|a| a.role == "Worker").unwrap().id;
    let worker_driver = s
        .drivers()
        .find(|d| d.driver.agent == worker)
        .expect("worker driver");
    assert_eq!(worker_driver.driver.purpose, RunPurpose::Work);
    assert_eq!(worker_driver.driver.parent_run, Some(ceo_driver.driver.run));
    assert_ne!(worker_driver.driver.run, ceo_driver.driver.run);
    w.finish().await;
}
