//! A landing on main the gate holds, in-process on the fake clock. At "Medium and up" the lead's
//! accept of its worker's task leaves the task Promoting, with its landing held. Approve lands it
//! and Deny sends the task back to the worker; either way the lead is told through its inbox.

mod common;

use common::*;
use x100_core::action::{ActionState, AskMeAbout, Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-merges"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The chief has a worker write the site, accepts it, and reports.
[[turn]]
when = { input_contains = "A task for you: Write the site" }
repeat = true
steps = [
  { write = "site.html", content = "<p>Fernleaf</p>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Current task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Site", charter = "Writes the site." } }, task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Current task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Site written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted: {{input}}" }]
"#;

async fn held_merge(w: &World) -> (x100_core::id::ActionId, x100_core::id::TaskId) {
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::AskMeAbout(AskMeAbout::MediumAndUp)),
        )
        .unwrap();
    w.send("Ship it").await;
    w.until("the landing is held", |s| {
        s.held_actions()
            .any(|a| matches!(a.action.request, Request::Merge { .. }))
    })
    .await;
    let s = w.state();
    let task = s
        .tasks()
        .find(|t| t.task.title == "Write the site")
        .expect("the worker's task")
        .task
        .id;
    let merge = s
        .held_actions()
        .find(|a| a.action.request == Request::Merge { task })
        .expect("the task's merge")
        .action
        .id;
    assert!(matches!(
        s.task(task).unwrap().state,
        TaskState::InReview(_, _, x100_core::task::ReviewState::Approved)
    ));
    (merge, task)
}

fn told(w: &World, action: x100_core::id::ActionId) -> Option<Option<String>> {
    w.log().into_iter().find_map(|e| match e.event {
        ProjectEvent::Agent {
            event:
                x100_core::agent::AgentEvent::Delivered {
                    what:
                        InboxItem::Decision {
                            action: a, result, ..
                        },
                    ..
                },
            ..
        } if a == action => Some(result),
        _ => None,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_landing_on_main_is_done_and_the_lead_told() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let (merge, task) = held_merge(&w).await;
    assert!(
        read(&w.project_dir().join("site.html")).is_none(),
        "main is untouched"
    );

    w.orch
        .decide(w.project, merge, Decision::Approved)
        .await
        .unwrap();
    let s = w.state();
    assert_eq!(s.action(merge).unwrap().state, ActionState::CarriedOut);
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("site.html")).as_deref(),
        Some("<p>Fernleaf</p>")
    );
    assert_eq!(told(&w, merge), Some(Some("It landed on main.".into())));
    // Decided once, it cannot be decided again.
    assert!(
        w.orch
            .decide(w.project, merge, Decision::Denied)
            .await
            .is_err()
    );
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_landing_sends_the_task_back_and_the_lead_is_told() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let (merge, task) = held_merge(&w).await;
    w.orch
        .decide(w.project, merge, Decision::Denied)
        .await
        .unwrap();
    let s = w.state();
    assert_eq!(s.action(merge).unwrap().state, ActionState::Denied);
    // Denied, it stays In review with changes requested of its worker.
    assert!(
        s.task(task)
            .unwrap()
            .state
            .review()
            .is_some_and(|r| r.workers_turn()),
        "{:?}",
        s.task(task).unwrap().state
    );
    assert!(
        read(&w.project_dir().join("site.html")).is_none(),
        "main is untouched"
    );
    let result = told(&w, merge).expect("the lead is told").unwrap();
    assert!(result.contains("went back"), "{result}");
    w.finish().await;
}
