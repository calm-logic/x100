//! A task handed on whole (T-064, T-128), on the fake harness, real git and the real store. The
//! chief gives Tech a task, Tech hands it on whole to Coder, and the check fails Coder's first
//! merge. Each agent is told what is its to do: Tech that the task is back with Coder to resolve,
//! Coder that it is back with it to resolve, and the task stays In review with changes requested.
//! Coder's fix merges once, and the task is Done: Tech, which handed it on, reviewed it, and
//! nobody above Tech is asked to review it again (T-128 was merged three times for one commit
//! before this, 2026-12-02).

mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, MergeReview};
use x100_core::task::{ChangesBy, ReviewState, TaskEvent, TaskState};

const SCRIPT: &str = r#"
[harness]
name = "fake-handed-merge"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# Every task under the builder's is done: the chief reports it, and is asked to review nothing.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Every task under it is done" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Shipped the marker." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship the marker", ask = "Ship the marker.", attachments = [] } }, effort = "medium" } }, save = "marker" },
  { call = { wait = { on = { report = "{{marker.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships it.", done = 10 } } } },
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
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "check failed: your turn" }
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
async fn a_handed_on_task_is_reviewed_once_by_whoever_handed_it_on_and_lands_once() {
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

    // The check failed Coder's first merge: changes are requested of Coder.
    w.until("Coder's first merge failed", |s| {
        task_titled(s, "Ship the marker").is_some_and(|t| {
            let r = s.task(t).unwrap();
            r.conflict.is_some()
                && r.state
                    .worked_by()
                    .is_some_and(|a| s.agent(a).is_some_and(|c| c.role == "Coder"))
        })
    })
    .await;
    let s = w.state();
    let marker = task_titled(&s, "Ship the marker").unwrap();
    assert_eq!(
        s.task(marker).unwrap().state.review(),
        Some(ReviewState::ChangesRequested(ChangesBy::Check)),
        "it stays In review"
    );
    let (ceo, tech, coder) = (agent(&s, "Chief"), agent(&s, "Tech"), agent(&s, "Coder"));
    let techs = read(&s, tech, marker).join("\n");
    assert!(
        techs.contains(&format!("It is back with {coder} (Coder) to resolve")),
        "Tech is told the task is back with Coder to resolve: {techs}"
    );
    let coders = read(&s, coder, marker).join("\n");
    assert!(
        coders.contains("check failed: your turn") && !coders.contains("You handed it to"),
        "Coder is told it is back with it to resolve: {coders}"
    );

    // Coder's fix merges, and the task is Done with it.
    w.until("the task is Done", |s| {
        matches!(s.task(marker).unwrap().state, TaskState::Done(..))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let log = w.log();
    let merged: Vec<_> = log
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Task { task, event: TaskEvent::Merged { .. } }
                if *task == marker)
        })
        .collect();
    assert_eq!(merged.len(), 1, "it lands once: {merged:?}");
    let reports = log
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Task { task, event: TaskEvent::Reported(_) }
                if *task == marker)
        })
        .count();
    assert_eq!(reports, 2, "Coder's two reports, and none of Tech's");
    // Nobody above Tech, its reviewer, is asked to review it.
    let asked_above = log.iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent {
            agent,
            event: AgentEvent::Delivered { what: InboxItem::Report { task }, .. },
        } if *agent == ceo && *task == marker)
    });
    assert!(!asked_above, "the chief is asked to review nothing");
    // Its landing was the last open work under the builder's task, which the chief holds and
    // Tech accepted: the chief is woken to report the builder's task, and nobody else.
    let landed = merged[0].seq.0;
    let woken: Vec<_> = log
        .iter()
        .filter(|e| e.seq.0 > landed)
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what, .. },
            } => Some((*agent, what.clone())),
            _ => None,
        })
        .collect();
    let parent = s.task(marker).unwrap().task.parent.unwrap();
    assert!(
        woken.contains(&(ceo, InboxItem::Task { task: parent })),
        "{woken:?}"
    );
    assert!(
        woken.iter().all(|(a, i)| *a == ceo
            || matches!(i, InboxItem::WaitEnded { .. } | InboxItem::Finished { .. })),
        "nobody else is woken but by its own wait or accept: {woken:?}"
    );
    assert!(
        !s.task(marker)
            .unwrap()
            .thread
            .iter()
            .any(|e| matches!(&e.said, x100_core::comment::Said::Report { by, .. } if *by == tech))
    );
    // A task item of Coder's read now tells it nothing is its to do.
    let told = x100_orch::pack::describe(&s, coder, &InboxItem::Task { task: marker });
    assert!(
        !told.contains("You handed it to") && !told.contains("your turn"),
        "{told}"
    );
    w.finish().await;
}
