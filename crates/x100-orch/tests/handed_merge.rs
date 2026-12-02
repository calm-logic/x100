//! A failed merge of a task handed on whole (T-064), on the fake harness, real git and the real
//! store. The chief gives Tech a task, Tech hands it on whole to Coder, and the check fails
//! Coder's first merge. Each agent is told what is its to do: Tech that the task is back with Coder
//! to resolve, Coder that it is back with it to resolve. Coder's fix merges, the task is back with
//! Tech to report, and no item of Coder's, read after that, tells Coder the task is its to report.

mod common;

use std::time::Duration;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, MergeReview};
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-handed-merge"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Ship the marker" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging Tech's marker.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship the marker", ask = "Ship the marker.", attachments = [] } }, effort = "medium" } }, save = "marker" },
  { call = { wait = { on = { report = "{{marker.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships it.", done = 10 } } } },
]

# Back with Tech once Coder's work merged: Tech reports it, after a pause in which the test reads
# every item as it would be read then.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "it is back with you: when it is done" }
steps = [
  { sleep_ms = 1500 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Tech ships the marker." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship the marker" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes the marker.", manager = false } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { held = "{{input:Task}}" }, effort = "low" } } },
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Task}}", progress = { note = "Coder has it.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder's first try." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Report on}}", progress = { note = "Merging Coder's work.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "did not merge into your branch" }
steps = [
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Task}}", progress = { note = "Back with Coder to resolve.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder fixed it." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Report on}}", progress = { note = "Merging Coder's fix.", done = 70 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "back with you to resolve" }
steps = [
  { write = "fixed.txt", content = "fixed\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder fixed it." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Ship the marker" }
steps = [
  { write = "work.txt", content = "the marker\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder's first try." } } },
]

# Anything else that only says a wait is over: wait on a wake far off.
[[turn]]
when = { input_contains = "Your wait is over" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Done here.", done = 95 } } } },
]
"#;

fn set(w: &World, change: SettingChange) {
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(change))
        .unwrap();
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

/// What `agent` reads of each of its items about `task`, worded as now.
fn read(s: &ProjectState, agent: AgentId, task: TaskId) -> Vec<String> {
    s.agent(agent)
        .unwrap()
        .items
        .values()
        .filter(|i| match i {
            InboxItem::Task { task: t } | InboxItem::NotMerged { task: t, .. } => *t == task,
            _ => false,
        })
        .map(|i| x100_orch::pack::describe(s, agent, i))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_merge_of_a_handed_on_task_tells_each_agent_what_is_its_to_do() {
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    let w = World::new(setup).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        SettingChange::Check(Some(CheckCommand {
            command: "test -f fixed.txt".into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
            gates: CheckGates::Every,
        })),
    );
    w.send("Ship it").await;

    // The check failed Coder's first merge: the task is back with Coder.
    w.until("Coder's first merge failed", |s| {
        task_titled(s, "Ship the marker").is_some_and(|t| {
            let r = s.task(t).unwrap();
            r.conflict.is_some()
                && matches!(&r.state, TaskState::InProgress(a)
                    if s.agent(a.assignee).is_some_and(|c| c.role == "Coder"))
        })
    })
    .await;
    let s = w.state();
    let marker = task_titled(&s, "Ship the marker").unwrap();
    let (tech, coder) = (agent(&s, "Tech"), agent(&s, "Coder"));
    let techs = read(&s, tech, marker).join("\n");
    assert!(
        techs.contains(&format!("It is back with {coder} (Coder) to resolve")),
        "Tech is told the task is back with Coder to resolve: {techs}"
    );
    let coders = read(&s, coder, marker).join("\n");
    assert!(
        coders.contains("back with you to resolve") && !coders.contains("You handed it to"),
        "Coder is told it is back with it to resolve: {coders}"
    );

    // Coder's fix merged: the task is back with Tech, which reports it.
    w.until("the task is back with Tech", |s| {
        matches!(&s.task(marker).unwrap().state, TaskState::InProgress(a) if a.assignee == tech)
    })
    .await;
    let s = w.state();
    // A task item of Coder's read now, as one Coder had not read yet when the task moved on would
    // be: the conflict notice the daemon sent it, say.
    let told = x100_orch::pack::describe(&s, coder, &InboxItem::Task { task: marker });
    assert!(
        !told.contains("You handed it to") && !told.contains("back with you"),
        "Coder reads the task as if it were its own to report: {told}"
    );
    assert!(
        told.contains(&format!(
            "It is no longer with you: it is with {tech} (Tech) now"
        )),
        "{told}"
    );
    let techs = read(&s, tech, marker).join("\n");
    assert!(
        techs.contains(&format!(
            "You handed it to {coder} (Coder), who reported on it, and it is back with you"
        )),
        "{techs}"
    );
    w.until("the chief accepted Tech's report", |s| {
        matches!(
            s.task(marker).unwrap().state,
            TaskState::InReview(_, _, x100_core::task::ReviewState::Approved) | TaskState::Done(..)
        )
    })
    .await;
    w.finish().await;
}
