//! A worker that writes down each step of its own work as a task, as models were seen to do, which
//! filled the task list with minutiae. Before the task tree each `raise_task` here opened a task.
//! Now each is refused with words that send the step to `update_task`, the worker notes its steps
//! as progress, and the list holds only the work: the builder's epic, the lead's story and the
//! worker's task.

mod common;

use common::*;
use x100_core::action::Request;
use x100_core::event::ProjectEvent;
use x100_core::tool::ToolCall;

const SCRIPT: &str = r#"
[harness]
name = "fake-steps"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build the sign-up" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Sign-up page", ask = "A page to sign up.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { on = { report = "{{story.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Sign-up page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes pages." } }, task = { new = { level = "task", produces = ["code"], title = "Build the sign-up form", ask = "Email and a button.", attachments = [] } }, effort = "low" } }, save = "form" },
  { call = { wait = { on = { report = "{{form.task}}" }, task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

# The worker plans its own work as tasks, one per step.
[[turn]]
when = { start_pack_contains = "ROLE: UI\n", input_contains = "A task for you: Build the sign-up form" }
steps = [
  { call = { raise_task = { level = "task", produces = ["code"], title = "Write the HTML", ask = "The form's markup.", attachments = [], parent = "{{input:Task}}" } } },
  { call = { raise_task = { level = "task", produces = ["code"], title = "Add the CSS", ask = "Style it.", attachments = [], parent = "{{input:Task}}" } } },
  { call = { raise_task = { level = "task", produces = ["code"], title = "Test the form", ask = "Try it.", attachments = [], parent = "{{input:Task}}" } } },
  { write = "signup.html", content = "<form><input name=email><button>Join</button></form>\n" },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "HTML written and styled; tested by hand.", done = 90 } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The sign-up form is built.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The sign-up form is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The sign-up page is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The sign-up page is in." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Sign-up is live." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_workers_steps_are_progress_on_its_task_not_tasks() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Build the sign-up").await;
    w.settle().await;
    let s = w.state();
    let ui = w.agent("UI");

    let raised: Vec<Option<String>> = w
        .log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a)
                if a.agent == ui
                    && matches!(
                        &a.request,
                        Request::Tool {
                            call: ToolCall::RaiseTask { .. },
                            ..
                        }
                    ) =>
            {
                Some(s.action(a.id).unwrap().error.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(raised.len(), 3, "the worker tried a task per step");
    for why in &raised {
        let why = why.as_deref().expect("each step is refused as a task");
        assert!(why.contains("`update_task`"), "{why}");
    }

    let titles: Vec<&str> = s.tasks().map(|t| t.task.title.as_str()).collect();
    assert_eq!(
        titles.len(),
        3,
        "the epic, the story and the worker's task, and no step: {titles:?}"
    );
    let form = s
        .tasks()
        .find(|t| t.task.title == "Build the sign-up form")
        .unwrap();
    assert_eq!(
        form.progress.as_ref().map(|p| p.note.as_str()),
        Some("HTML written and styled; tested by hand."),
        "the steps are its progress"
    );
    w.finish().await;
}
