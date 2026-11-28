//! Temporary: the build that had the driver pin stores a log holding it, for a stored-log fixture.

mod common;
#[allow(dead_code)]
#[path = "../../x100-orch/tests/common/mcp.rs"]
mod mcp;
#[path = "handoff/rig.rs"]
mod rig;

use rig::*;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::task::{Outcome, TaskState};

const PIN: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO PIN" }
steps = [
  { call = { form_team = { leads = [{ role = "Helper", charter = "Helps.", effort = { min = "low", max = "high" }, budget = 5000000, driver = { model = "fake-o" } }] } }, save = "team" },
  { call = { set_driver = { agent = "{{team.Helper}}", driver = { model = "fake-a" } } } },
  { call = { delegate = { to = { child = "{{team.Helper}}" }, task = { new = { title = "Help", ask = "Help out.", attachments = [] } }, effort = "low" } } },
]

[[turn]]
when = { input_contains = "A task for you: Help" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Worker", charter = "Works.", driver = { model = "fake-o" } } }, task = { new = { title = "Sub", ask = "Do the part.", attachments = [] } }, effort = "low" } } },
]

[[turn]]
when = { input_contains = "A task for you: Sub" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Did the part." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_lead_and_worker_are_stored() {
    let turns = format!("{}{PIN}", set_up("PIN"));
    let rig = Rig::start("pin", &turns).await;
    rig.brief("PIN").await;
    rig.until("the worker reports", |p| {
        p.tasks().find_map(|t| match &t.state {
            TaskState::InReview(_, r) | TaskState::Promoting(_, r) | TaskState::Done(_, r)
                if t.task.title == "Sub" && r.outcome == Outcome::Completed =>
            {
                Some(())
            }
            _ => None,
        })
    })
    .await;
    let log = rig.log().await;
    assert!(log.iter().any(|e| matches!(
        &e.event,
        ProjectEvent::Agent {
            event: AgentEvent::DriverSet(Some(_)),
            ..
        }
    )));
    rig.finish().await;
}
