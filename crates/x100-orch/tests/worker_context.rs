mod common;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, TaskId};
use x100_core::run::{
    EndReason, Lease, LeaseEvent, LeaseStart, LeaseState, NextTask, RetireReason, Unfit,
};
use x100_core::task::TaskState;
use x100_core::thread::ItemBody;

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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Fix the defects" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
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
  { text = "session {{session}}" },
  { write = "d1.txt", content = "D1 to D4\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D1-D4." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Implementer\n", initial_context_contains = "YOU MOVED ON", input_contains = "A task for you: Fix D5-D9", resumed = true }
steps = [
  { usage = { input = 100, output = 100, cache_read = 1000 } },
  { text = "session {{session}}" },
  { write = "d5.txt", content = "D5 to D9, carrying on\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Carried on to D5-D9." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Implementer\n", input_contains = "A task for you: Fix D5-D9", resumed = false }
steps = [
  { usage = { input = 1100, output = 100, cache_write_short = 1000 } },
  { text = "session {{session}}" },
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

fn second_summary(s: &ProjectState) -> String {
    let task = s.task(task_titled(s, "Fix D5-D9")).unwrap();
    task.state.report().unwrap().summary.clone()
}

fn leases_of(s: &ProjectState, agent: AgentId) -> Vec<LeaseRecord> {
    s.agent(agent)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d).cloned())
        .collect()
}

fn session_of(lease: Lease) -> String {
    format!("session fake-session-{}-{}", lease.run, lease.generation)
}

fn sessions(w: &World, leases: &[Lease]) -> Vec<String> {
    let items = w
        .store
        .threads
        .read_agent(w.agent("Implementer"), None, 10_000)
        .unwrap();
    leases
        .iter()
        .map(|lease| {
            items
                .iter()
                .find_map(|(_, i)| match &i.body {
                    ItemBody::Text { text }
                        if i.lease == Some(*lease) && text.starts_with("session ") =>
                    {
                        Some(text.clone())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{lease} said no session"))
        })
        .collect()
}

async fn two_rounds(script: &str) -> (World, ProjectState, Vec<LeaseRecord>) {
    let w = World::new(Setup::new(script)).await;
    w.send("Fix the defects").await;
    w.until("the second round is reported", |s| reported(s, "Fix D5-D9"))
        .await;
    w.settle().await;
    let s = w.state();
    let leases = leases_of(&s, w.agent("Implementer"));
    assert_eq!(leases.len(), 2, "a connection for each round: {leases:#?}");
    assert_eq!(
        leases.iter().map(|d| d.run.task).collect::<Vec<_>>(),
        [
            Some(task_titled(&s, "Fix D1-D4")),
            Some(task_titled(&s, "Fix D5-D9"))
        ],
        "each round's connection works in that round's worktree"
    );
    (w, s, leases)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workers_follow_up_task_resumes_the_conversation_of_its_last() {
    let (w, s, leases) = two_rounds(&script("")).await;
    assert_eq!(
        leases[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(
        leases[1].grant.why,
        LeaseStart::Resumed {
            from: leases[0].lease
        }
    );
    assert_eq!(
        (&leases[1].grant.model, leases[1].grant.harness),
        (&leases[0].grant.model, leases[0].grant.harness),
        "the same harness and model"
    );
    assert_eq!(second_summary(&s), "Carried on to D5-D9.");
    assert_eq!(leases[1].spent.usage.cache_read, 1000);
    let (a, b) = (leases[0].lease, leases[1].lease);
    assert_ne!(b.run, a.run, "the carried conversation is a new run");
    assert_eq!(b, Lease::first(b.run), "its first lease");
    assert_eq!(
        sessions(&w, &[a, b]),
        [session_of(a), session_of(a)],
        "the new run's first lease goes on in the old run's session"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_delegated_fresh_starts_clean() {
    let (w, s, leases) = two_rounds(&script(", fresh = true")).await;
    assert_eq!(
        leases[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::NextTask(NextTask::Fresh)))
    );
    assert_eq!(
        leases[1].grant.why,
        LeaseStart::NewTask {
            task: task_titled(&s, "Fix D5-D9")
        }
    );
    assert_eq!(second_summary(&s), "Started D5-D9 cold.");
    let (a, b) = (leases[0].lease, leases[1].lease);
    assert_ne!(b.run, a.run);
    assert_eq!(
        sessions(&w, &[a, b]),
        [session_of(a), session_of(b)],
        "a fresh follow-up starts a session of its own"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_on_another_model_starts_clean() {
    let (w, s, leases) =
        two_rounds(&script(r#", models = [{ model = "big", effort = "low" }]"#)).await;
    assert_eq!(leases[0].grant.model.0, "small");
    assert_eq!(
        leases[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::Unfit(Unfit::OffTheList)))
    );
    assert_eq!(leases[1].grant.model.0, "big");
    assert!(
        !matches!(leases[1].grant.why, LeaseStart::Resumed { .. }),
        "{:?}",
        leases[1].grant.why
    );
    assert_eq!(second_summary(&s), "Started D5-D9 cold.");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_conversation_is_compacted_before_it_goes_on() {
    let script = SCRIPT
        .replace(
            "{HEAD}",
            "\n[compaction]\ncontext_after = 10000\nsteps = []\n",
        )
        .replace("{FIRST}", "{ context = 90000 },")
        .replace("{NEXT}", "");
    let (w, s, leases) = two_rounds(&script).await;
    let first = leases[0].lease;
    let compacted = w.log().iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Lease { lease, event: LeaseEvent::Compacted } if *lease == first
        )
    });
    assert!(
        compacted,
        "the first connection compacted before it moved on"
    );
    assert_eq!(
        leases[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::NextTask(
            NextTask::Carried
        )))
    );
    assert_eq!(leases[1].grant.why, LeaseStart::Resumed { from: first });
    assert_eq!(second_summary(&s), "Carried on to D5-D9.");
    w.finish().await;
}
