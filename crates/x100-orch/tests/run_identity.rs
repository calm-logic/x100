mod common;

use common::*;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::run::LeaseEvent;
use x100_core::task::{TaskEvent, TaskState, Verdict};

const HEAD: &str = r#"
[harness]
name = "fake-identity"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 3600
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Fix the defects" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Fix the defects", ask = "Fix them all.", attachments = [] } }, effort = "medium" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech fixes them.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "A task for you: Fix D5-D9" }
steps = [
  { text = "on D5-D9" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D5-D9." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "Start D5 with the parser." }
steps = [
  { usage = { input = 5000, output = 500 } },
  { text = "noted, with no task in hand" },
]
"#;

const AFTER_A_TASK: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Fix the defects" }
steps = [
  { call = { delegate = { name = "Implementer", task = { new = { title = "Fix D1-D4", ask = "Fix defects D1 to D4.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D1-D4.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "A task for you: Fix D1-D4" }
steps = [
  { usage = { input = 1000, output = 100 } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D1-D4." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fixed D1-D4." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { message = { to = { agent = "{{input:From}}" }, body = "Start D5 with the parser.", attachments = [] } } },
  { call = { delegate = { name = "Spare", task = { new = { title = "Fix D5-D9", ask = "Fix defects D5 to D9.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { reassign_task = { task = "{{b.task}}", to = "{{input:From}}" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D5-D9.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Spare\n" }
repeat = true
steps = [{ text = "Tech gave this to Implementer." }]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fixed D5-D9." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both are in.", done = 90 } } } },
]
"#;

const AFTER_NO_TASK: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Fix the defects" }
steps = [
  { call = { delegate = { name = "Implementer", task = { new = { title = "Fix D1-D4", ask = "Fix defects D1 to D4.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D1-D4.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "A task for you: Fix D1-D4" }
steps = [
  { usage = { input = 1000, output = 100 } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D1-D4." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fixed D1-D4." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { message = { to = { agent = "{{input:From}}" }, body = "Read the code first.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer reads the code.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "Read the code first." }
steps = [
  { call = { message = { to = { agent = "{{input:From}}" }, body = "I have read the code.", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "I have read the code." }
steps = [
  { call = { delegate = { name = "Spare", task = { new = { title = "Fix D5-D9", ask = "Fix defects D5 to D9.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { reassign_task = { task = "{{b.task}}", to = "{{input:From}}" } } },
  { call = { message = { to = { agent = "{{input:From}}" }, body = "Start D5 with the parser.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D5-D9.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Spare\n" }
repeat = true
steps = [{ text = "Tech gave this to Implementer." }]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fixed D5-D9." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both are in.", done = 90 } } } },
]
"#;

fn titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .unwrap_or_else(|| panic!("no task {title}"))
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn first_seq(log: &[Envelope<ProjectEvent>], hit: impl Fn(&ProjectEvent) -> bool) -> usize {
    log.iter()
        .position(|e| hit(&e.event))
        .expect("the event is in the log")
}

fn turns_after(
    s: &ProjectState,
    log: &[Envelope<ProjectEvent>],
    from: usize,
    agent: AgentId,
) -> Vec<(x100_core::run::Lease, Option<TaskId>)> {
    log[from..]
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::TurnStarted { .. },
            } => s.lease(*lease).filter(|r| r.run.agent == agent),
            _ => None,
        })
        .map(|r| (r.lease, r.run.task))
        .collect()
}

async fn finished(script: &str) -> (World, ProjectState, Vec<Envelope<ProjectEvent>>) {
    let w = World::new(Setup::new(script)).await;
    w.send("Fix the defects").await;
    w.until("the second task is accepted", |s| done(s, "Fix D5-D9"))
        .await;
    w.settle().await;
    w.assert_log_folds();
    let (s, log) = (w.state(), w.log());
    (w, s, log)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_beside_the_next_task_is_worked_in_that_tasks_run_not_the_finished_ones() {
    let (w, s, log) = finished(&format!("{HEAD}{AFTER_A_TASK}")).await;
    let worker = w.agent("Implementer");
    let (a, b) = (titled(&s, "Fix D1-D4"), titled(&s, "Fix D5-D9"));
    let accepted = first_seq(
        &log,
        |e| matches!(e, ProjectEvent::Task { task, event: TaskEvent::Reviewed(Verdict::Accept) } if *task == a),
    );
    let turns = turns_after(&s, &log, accepted, worker);
    assert!(!turns.is_empty(), "the worker works after A is accepted");
    assert!(
        turns.iter().all(|(_, task)| *task == Some(b)),
        "every turn after A's acceptance is in B's run: {turns:?}"
    );
    let spent_at_acceptance = ProjectState::fold(&log[..=accepted])
        .expect("the prefix folds")
        .task(a)
        .unwrap()
        .spent;
    assert_eq!(
        s.task(a).unwrap().spent,
        spent_at_acceptance,
        "nothing is charged to A once it is accepted"
    );
    assert_eq!(
        s.runs().filter(|r| r.run.task == Some(a)).count(),
        1,
        "A has one run"
    );
    assert!(
        s.leases()
            .filter(|l| l.run.agent == worker)
            .all(|l| l.task == l.run.task),
        "every lease acts for its run's task"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_beside_a_task_is_not_worked_in_the_run_for_no_task() {
    let (w, s, log) = finished(&format!("{HEAD}{AFTER_NO_TASK}")).await;
    let worker = w.agent("Implementer");
    let b = titled(&s, "Fix D5-D9");
    let delegated = first_seq(
        &log,
        |e| matches!(e, ProjectEvent::Task { task, .. } if *task == b),
    );
    let turns = turns_after(&s, &log, delegated, worker);
    assert!(!turns.is_empty(), "the worker works on B");
    assert!(
        turns.iter().all(|(_, task)| *task == Some(b)),
        "every turn after B is delegated is in B's run: {turns:?}"
    );
    assert!(
        s.leases()
            .filter(|l| l.run.agent == worker && l.run.task.is_none())
            .all(|l| l.task.is_none()),
        "the run for no task never acts for B"
    );
    assert_eq!(
        s.runs()
            .filter(|r| r.run.task == Some(b) && r.run.agent == worker)
            .count(),
        1,
        "B has one run of the worker's"
    );
    assert!(
        s.runs()
            .filter(|r| r.run.task == Some(b) && r.run.agent != worker)
            .all(|r| !r.is_open()),
        "the run B was delegated in before it was reassigned is closed"
    );
    w.finish().await;
}
