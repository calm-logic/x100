//! A worker keeps its conversation from one task to the next, on the fake harness, real git and
//! the real store. Tech gives Implementer, which runs one driver at a time, a first round of
//! fixes; when the report comes in, Tech gives it a second round. Implementer's driver sits warm
//! on the first round. A driver works in its task's worktree and sandbox, so the second round
//! runs on a driver of its own, which resumes the first's provider session: the conversation and
//! its prompt cache go on. The second round starts clean when Tech delegates it fresh or on
//! another model.

mod common;

use common::*;
use x100_core::driver::{
    DriverEvent, DriverState, EndReason, NextTask, RetireReason, StartReason, Unfit,
};
use x100_core::event::ProjectEvent;
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;

/// `{NEXT}` is what Tech adds to its delegation of the second round; `{HEAD}` comes before the
/// turns, for the compaction a script sets.
const SCRIPT: &str = r#"
[harness]
name = "fake-context"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 3600
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1 }

[[model]]
model = "big"
context_window = 200000
cache_lifetime_secs = 3600
efforts = ["low", "medium", "high"]
price = { input = 10.0, output = 50.0, cache_read = 1.0 }
{HEAD}
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Fix the defects" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Fix the defects", ask = "Fix them all.", attachments = [] } }, effort = "medium" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech fixes them.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Fix the defects" }
steps = [
  { call = { create_worker = { role = "Implementer", charter = "Fixes defects." } }, save = "i" },
  { call = { delegate = { to = { child = "{{i.agent}}" }, task = { new = { title = "Fix D1-D4", ask = "Fix defects D1 to D4.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D1-D4.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Fixed D1-D4." }
steps = [
  { call = { delegate = { to = { child = "{{input:From}}" }, task = { new = { title = "Fix D5-D9", ask = "Fix defects D5 to D9.", attachments = [] } }, effort = "low"{NEXT} } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D5-D9.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on Fix D5-D9" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both rounds are in.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Implementer\n", input_contains = "A task for you: Fix D1-D4" }
steps = [
  { usage = { input = 1000, output = 100, cache_write_short = 900 } },
  {FIRST}
  { write = "d1.txt", content = "D1 to D4\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D1-D4." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Implementer\n", initial_context_contains = "YOU MOVED ON", input_contains = "A task for you: Fix D5-D9", resumed = true }
steps = [
  { usage = { input = 100, output = 100, cache_read = 1000 } },
  { write = "d5.txt", content = "D5 to D9, carrying on\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Carried on to D5-D9." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Implementer\n", input_contains = "A task for you: Fix D5-D9", resumed = false }
steps = [
  { usage = { input = 1100, output = 100, cache_write_short = 1000 } },
  { write = "d5.txt", content = "D5 to D9, from scratch\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Started D5-D9 cold." } } },
]
"#;

fn script(next: &str) -> String {
    SCRIPT
        .replace("{HEAD}", "")
        .replace("{FIRST}", "")
        .replace("{NEXT}", next)
}

fn task_titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .unwrap_or_else(|| panic!("no task {title}"))
}

fn reported(s: &ProjectState, title: &str) -> bool {
    s.tasks().any(|t| {
        t.task.title == title && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
    })
}

/// What Implementer said of the second round, which says which of its turns ran.
fn second_summary(s: &ProjectState) -> String {
    let task = s.task(task_titled(s, "Fix D5-D9")).unwrap();
    task.state.report().unwrap().summary.clone()
}

fn drivers_of(s: &ProjectState, agent: AgentId) -> Vec<DriverRecord> {
    s.agent(agent)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d).cloned())
        .collect()
}

/// Runs the script until Implementer has reported the second round, and gives its drivers.
async fn two_rounds(script: &str) -> (World, ProjectState, Vec<DriverRecord>) {
    let w = World::new(Setup::new(script)).await;
    w.send("Fix the defects").await;
    w.until("the second round is reported", |s| reported(s, "Fix D5-D9"))
        .await;
    w.settle().await;
    let s = w.state();
    let drivers = drivers_of(&s, w.agent("Implementer"));
    assert_eq!(drivers.len(), 2, "a driver for each round: {drivers:#?}");
    assert_eq!(
        drivers.iter().map(|d| d.driver.task).collect::<Vec<_>>(),
        [
            Some(task_titled(&s, "Fix D1-D4")),
            Some(task_titled(&s, "Fix D5-D9"))
        ],
        "each round's driver works in that round's worktree"
    );
    (w, s, drivers)
}

/// The seen case: the follow-up task goes on in the conversation of the first. The first driver
/// ends saying its conversation goes on, the second resumes its session, is told it moved to a
/// new working directory, and reads its prompt from the cache.
#[tokio::test(flavor = "multi_thread")]
async fn a_workers_follow_up_task_resumes_the_conversation_of_its_last() {
    let (w, s, drivers) = two_rounds(&script("")).await;
    assert_eq!(
        drivers[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(
        drivers[1].driver.why,
        StartReason::Resumed {
            from: drivers[0].driver.id
        }
    );
    assert_eq!(
        (&drivers[1].driver.model, drivers[1].driver.harness),
        (&drivers[0].driver.model, drivers[0].driver.harness),
        "the same harness and model"
    );
    assert_eq!(second_summary(&s), "Carried on to D5-D9.");
    assert_eq!(drivers[1].spent.usage.cache_read, 1000);
    w.finish().await;
}

/// A follow-up delegated `fresh` starts in a new conversation, and the first driver's end says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_delegated_fresh_starts_clean() {
    let (w, s, drivers) = two_rounds(&script(", fresh = true")).await;
    assert_eq!(
        drivers[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::NextTask(NextTask::Fresh)))
    );
    assert_eq!(
        drivers[1].driver.why,
        StartReason::NewTask {
            task: task_titled(&s, "Fix D5-D9")
        }
    );
    assert_eq!(second_summary(&s), "Started D5-D9 cold.");
    w.finish().await;
}

/// A follow-up to run on another model starts clean on it, and the first driver's end gives the
/// router's reason.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_on_another_model_starts_clean() {
    let (w, s, drivers) =
        two_rounds(&script(r#", models = [{ model = "big", effort = "low" }]"#)).await;
    assert_eq!(drivers[0].driver.model.0, "small");
    assert_eq!(
        drivers[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::Unfit(Unfit::OffTheList)))
    );
    assert_eq!(drivers[1].driver.model.0, "big");
    assert!(
        !matches!(drivers[1].driver.why, StartReason::Resumed { .. }),
        "{:?}",
        drivers[1].driver.why
    );
    assert_eq!(second_summary(&s), "Started D5-D9 cold.");
    w.finish().await;
}

/// A driver whose context reached `compact_at_context` on its last task compacts before its
/// conversation goes on to the next, and then carries it on.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_conversation_is_compacted_before_it_goes_on() {
    let script = SCRIPT
        .replace(
            "{HEAD}",
            "\n[compaction]\ncontext_after = 10000\nsteps = []\n",
        )
        .replace("{FIRST}", "{ context = 90000 },")
        .replace("{NEXT}", "");
    let (w, s, drivers) = two_rounds(&script).await;
    let first = drivers[0].driver.id;
    let compacted = w.log().iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Driver { driver, event: DriverEvent::Compacted } if *driver == first
        )
    });
    assert!(compacted, "the first driver compacted before it moved on");
    assert_eq!(
        drivers[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(drivers[1].driver.why, StartReason::Resumed { from: first });
    assert_eq!(second_summary(&s), "Carried on to D5-D9.");
    w.finish().await;
}
