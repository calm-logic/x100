//! A worker checkpoints normal work for an urgent arrival, then hears a priority change.

mod common;

use common::*;
use x100_core::capacity::Priority;
use x100_core::comment::Target;
use x100_core::party::Actor;
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-task-priority"
[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Order the work" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Plan", ask = "Coordinate the work.", attachments = [] } }, effort = "low" } }, save = "plan" },
  { call = { wait = { on = { report = "{{plan.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Plan" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Dev", charter = "Does the work.", manager = false } }, task = { new = { title = "Normal", ask = "Start normal work.", attachments = [] } }, effort = "low" } }, save = "normal" },
  { call = { delegate = { to = { child = "{{normal.agent}}" }, task = { new = { title = "Later", ask = "Background work.", attachments = [] } }, effort = "low", priority = "later" } }, save = "later" },
  { call = { wait = { on = { report = "{{normal.task}}" }, task = "{{input:Current task}}", progress = { note = "Normal and later assigned." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "A task for you: Normal" }
steps = [
  { call = { update_task = { task = "{{input:Current task}}", progress = { note = "Normal work started." } } }, save = "normal" },
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Continue normal work." } } } }, save = "job" },
  { call = { wait = { on = { job = "{{job.job}}" }, task = "{{normal.task}}", progress = { note = "Normal work waits for its check." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "New urgent request" }
steps = [
  { call = { delegate = { to = { child = "{{normal.agent}}" }, task = { new = { title = "Urgent", ask = "Do this first.", attachments = [] } }, effort = "low", priority = "urgent" } }, save = "urgent" },
  { call = { wait = { on = { report = "{{urgent.task}}" }, task = "{{input:Current task}}", progress = { note = "Urgent assigned." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "A task for you: Urgent" }
steps = [
  { call = { update_task = { task = "{{normal.task}}", progress = { note = "Checkpoint: set normal work aside for urgent work." } } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Urgent done first." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Urgent done first." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { prioritize = { task = "{{later.task}}", priority = "urgent" } } },
  { call = { wait = { on = { report = "{{later.task}}" }, task = "{{input:Current task}}", progress = { note = "Background work is urgent now." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "priority from later to urgent" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Reprioritized work done second." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Reprioritized work done second." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { report = "{{normal.task}}" }, task = "{{input:Current task}}", progress = { note = "Normal work is still checkpointed." } } } },
]
"#;

const FIRST_URGENT: &str = r#"
[harness]
name = "fake-first-urgent"
[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
[[turn]]
when = { input_contains = "\nStart urgently" }
steps = [
  { call = { set_up_project = { name = "Urgent", intent = "Urgent work.", brief = "First urgent task.", priority = "urgent" } } },
]
[[turn]]
when = { input_contains = "A task for you: Start urgently" }
steps = [
  { call = { message = { to = "builder", body = "May I proceed with urgent work?", attachments = [] } }, save = "question" },
  { call = { wait = { on = { reply = { message = "{{question.message}}", from = "builder" } }, task = "{{input:Current task}}", progress = { note = "Urgent work opened." } } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_urgent_first_request_opens_an_urgent_builder_task() {
    let w = World::new(Setup {
        start: Start::New,
        ..Setup::new(FIRST_URGENT)
    })
    .await;
    w.say("Start urgently").await;
    w.settle().await;
    let s = w.state();
    let task = s
        .tasks()
        .find(|t| t.task.ask == "First urgent task.")
        .expect("the chief opened the first task");
    assert_eq!(task.priority, Priority::Urgent);
    assert!(matches!(task.state, TaskState::InProgress(_)));
    assert_eq!(s.current_task(w.ceo).unwrap().task.id, task.task.id);
    assert_eq!(task.progress.as_ref().unwrap().note, "Urgent work opened.");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn urgent_arrival_and_priority_changes_take_precedence_at_the_next_turn() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Order the work").await;
    w.settle().await;
    let s = w.state();
    let task = |title: &str| s.tasks().find(|t| t.task.title == title).unwrap().task.id;
    let normal = task("Normal");
    let later = task("Later");
    let plan = task("Plan");
    let dev = w.agent("Dev");
    let tech = w.agent("Tech");
    assert_eq!(s.current_task(dev).unwrap().task.id, normal);
    assert_eq!(s.task(later).unwrap().priority, Priority::Later);
    assert!(
        s.task(normal)
            .unwrap()
            .progress
            .as_ref()
            .unwrap()
            .note
            .contains("waits for its check")
    );
    let driver = s.agent(dev).unwrap().drivers[0];
    let pack = w.orch.start_pack(w.project, driver).unwrap();
    assert!(pack.contains("Priority: normal"), "{pack}");
    assert!(pack.contains("[later]: Later"), "{pack}");

    w.orch
        .comment(
            w.project,
            Target::Task(plan),
            "New urgent request".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.until("the reprioritized work is reported", |s| {
        s.tasks().any(|t| {
            t.task.title == "Later"
                && matches!(
                    t.state,
                    TaskState::InReview(..) | TaskState::Done(..) | TaskState::Promoting(..)
                )
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let reports: Vec<_> = w
        .log()
        .into_iter()
        .filter_map(|e| {
            if e.by != Actor::Agent(dev) {
                return None;
            }
            match e.event {
                x100_core::event::ProjectEvent::Task {
                    task,
                    event: x100_core::task::TaskEvent::Reported(_),
                } => Some(s.task(task).unwrap().task.title.clone()),
                _ => None,
            }
        })
        .collect();
    assert_eq!(reports, ["Urgent", "Later"]);
    assert!(matches!(
        s.task(normal).unwrap().state,
        TaskState::InProgress(_)
    ));
    assert!(
        s.task(normal)
            .unwrap()
            .progress
            .as_ref()
            .unwrap()
            .note
            .contains("Checkpoint")
    );
    assert!(s.task(later).unwrap().thread.iter().any(|e| serde_json::to_value(&e.said).unwrap() == serde_json::json!({ "priority_changed": { "by": { "agent": tech }, "before": "later", "priority": "urgent" } })));
    assert!(w.log().iter().any(|e| match &e.event {
        x100_core::event::ProjectEvent::Agent { agent, event: x100_core::agent::AgentEvent::Delivered { what, .. } } if *agent == dev => serde_json::to_value(what).unwrap() == serde_json::json!({ "priority_changed": { "task": later, "by": { "agent": tech }, "before": "later", "priority": "urgent" } }),
        _ => false,
    }));
    w.finish().await;
}
