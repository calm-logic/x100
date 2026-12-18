mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::Target;
use x100_core::event::ProjectEvent;
use x100_core::fold::{ProjectState, Stuck, WaitingKind};
use x100_core::id::{AgentId, InboxItemId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::party::Party;
use x100_core::run::{Failure, LeaseEvent, LeaseState, RunPurpose};
use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure, TaskState};
use x100_core::thread::ItemBody;
use x100_core::time::{Clock, Timestamp};

const SCRIPT: &str = r#"
[harness]
name = "fake-failures"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The project lead hands each kind of trouble to an Ops lead, which hands it to a new worker; each
# waits on the report from below.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Trouble: " }
steps = [
  { call = { delegate = { name = "Ops", task = { new = { title = "{{input:Trouble}}", ask = "As the brief says.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated; waiting on Ops.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Ops's report is in." } } },
]

# A worker whose worktree is a file cannot start: Ops plants one where the worker's worktree
# goes (named by the last ten characters of each id, lowercase), before the worker's first connection starts, as the loop runs one turn at a time.
[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "A task for you: no-start" }
steps = [
  { call = { delegate = { name = "Worker", task = { new = { title = "no-start", ask = "As the brief says.", attachments = [] } }, effort = "low" } }, save = "job" },
  { run = "touch ../$(printf %s {{job.agent}} | tail -c 10 | tr A-Z a-z)-$(printf %s {{job.run}} | tail -c 10 | tr A-Z a-z)" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated; waiting on the worker.", done = 10 } } } },
]

# Told its worker could not start, Ops waits on.
[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "could not start" }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Its worker could not start; waiting.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "A task for you" }
steps = [
  { call = { delegate = { name = "Worker", task = { new = { title = "{{input:A task for you}}", ask = "As the brief says.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated; waiting on the worker.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Ops\n", input_contains = "Reviewed: " }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The worker's report is in." } } },
]

# A worker's second connection, after the first crashed: it shows what it was given.
[[turn]]
when = { start_pack_contains = "which failed: its process exited with code 3" }
steps = [
  { text = "{{input}}" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done on the second connection." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Worker\n", input_contains = "no-start" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Started once mended." } } },
]

[[turn]]
when = { input_contains = "Go on now" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done once told to go on." } } },
]

[[turn]]
when = { input_contains = "crash-once" }
steps = [{ text = "Working." }, { crash = 3 }]

[[turn]]
when = { input_contains = "crash-always" }
repeat = true
steps = [{ text = "Working." }, { crash = 4 }]

[[turn]]
when = { input_contains = "crash-unaccepted" }
repeat = true
steps = [{ crash = 5 }]

[[turn]]
when = { input_contains = "save-then-stop" }
steps = [{ write = "saved.txt", content = "Half done.\n" }, { text = "Still thinking." }]

[[turn]]
when = { input_contains = "never-finish" }
repeat = true
steps = [{ text = "Still thinking." }]

[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [{ text = "Still thinking." }]
"#;

async fn delegate(trouble: &str) -> (World, TaskId) {
    let w = World::new(Setup::new(SCRIPT)).await;
    let brief = w.send(&format!("Trouble: {trouble}")).await;
    (w, brief)
}

fn worker_task(s: &ProjectState) -> (AgentId, TaskId) {
    let worker = agent(s, "Worker");
    let task = s
        .tasks()
        .find(|t| t.state.assignment().is_some_and(|a| a.assignee == worker))
        .expect("the worker's task")
        .task
        .id;
    (worker, task)
}

fn report(s: &ProjectState, task: TaskId) -> Report {
    match &s.task(task).unwrap().state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => r.clone(),
        other => panic!("not reported: {}", other.name()),
    }
}

fn worker(s: &ProjectState) -> Option<AgentId> {
    s.agents().find(|a| a.name == "Worker").map(|a| a.id)
}

fn retry(s: &ProjectState, agent: AgentId) -> Option<(JobId, Timestamp)> {
    s.jobs().find_map(|j| match (&j.job.does, j.state) {
        (
            ProjectJob::Routine(ProjectRoutine::RetryHeld { agent: a }),
            JobState::Scheduled { due, .. },
        ) if *a == agent => Some((j.job.id, due)),
        _ => None,
    })
}

fn delivered(w: &World, agent: AgentId) -> Vec<(InboxItemId, InboxItem)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                agent: a,
                event: AgentEvent::Delivered { item, what },
            } if a == agent => Some((item, what)),
            _ => None,
        })
        .collect()
}

fn reported(w: &World, task: TaskId) -> bool {
    w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if *t == task)
    })
}

fn ends(s: &ProjectState, agent: AgentId) -> Vec<LeaseState> {
    s.agent(agent)
        .unwrap()
        .leases
        .iter()
        .map(|d| s.lease(*d).unwrap().state.clone())
        .collect()
}

fn reached_delegator(w: &World, task: TaskId) -> bool {
    let s = w.state();
    let Some(Party::Agent(delegator)) = s
        .task(task)
        .unwrap()
        .state
        .assignment()
        .map(|a| a.delegator)
    else {
        return false;
    };
    w.log().iter().any(|e| matches!(&e.event,
        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::Reviewed { task: t, .. }, .. } }
            if *agent == delegator && *t == task))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_whose_connection_crashes_is_finished_by_the_next_and_reported() {
    let (w, brief) = delegate("crash-once").await;
    w.settle().await;
    let s = w.state();
    let (worker, task) = worker_task(&s);
    let leases = &s.agent(worker).unwrap().leases;
    assert_eq!(leases.len(), 2);
    assert_eq!(
        s.lease(leases[0]).unwrap().state,
        LeaseState::Failed(Failure::ProcessExited { code: Some(3) })
    );
    let r = report(&s, task);
    assert_eq!(
        (r.outcome, r.summary.as_str()),
        (Outcome::Completed, "Done on the second connection.")
    );
    assert!(reached_delegator(&w, task));
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));

    let items = delivered(&w, worker);
    let task_item = items
        .iter()
        .find(|(_, what)| *what == InboxItem::Task { task })
        .map(|(id, _)| *id)
        .expect("the worker's task item");
    let crashed = Failure::ProcessExited { code: Some(3) };
    let told: Vec<_> = items
        .iter()
        .filter(|(_, what)| matches!(what, InboxItem::TurnFailed { .. }))
        .collect();
    assert_eq!(
        told.iter()
            .map(|(_, what)| what.clone())
            .collect::<Vec<_>>(),
        vec![InboxItem::TurnFailed {
            task: Some(task),
            failure: crashed.clone(),
            redoing: vec![task_item],
        }]
    );
    let log = w.log();
    let failed = log
        .iter()
        .position(|e| {
            matches!(&e.event, ProjectEvent::Lease { lease, event: LeaseEvent::Failed(f) }
                if *lease == leases[0] && *f == crashed)
        })
        .expect("the first connection's failure");
    assert!(
        matches!(&log[failed + 1].event, ProjectEvent::Agent { agent, event: AgentEvent::Delivered { item, .. } }
            if *agent == worker && *item == told[0].0),
        "the word follows the failure in the same append"
    );
    let shown: Vec<String> = w
        .store
        .threads
        .read_agent(worker, None, 1000)
        .unwrap()
        .into_iter()
        .filter(|(_, e)| e.lease == Some(leases[1]))
        .filter_map(|(_, e)| match e.body {
            ItemBody::Text { text } => Some(text),
            _ => None,
        })
        .collect();
    let input = shown
        .iter()
        .find(|t| t.contains("You were cut off before you finished"))
        .unwrap_or_else(|| panic!("the second connection's input: {shown:?}"));
    let expected = format!(
        "You were cut off before you finished: its process exited with code 3.\nFailure: \
         process_exited\nTask: {task}\nWhat you had been given waits for you again, here or \
         later:\n- {task_item}: A task for you: crash-once\nYou may have done part of it before \
         that: check your worktree and what your calls recorded before you redo anything."
    );
    assert!(input.contains(&expected), "{input}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_whose_connections_keep_crashing_is_held_with_its_task_and_tries_again_on_news() {
    let setup = Setup::new(SCRIPT);
    let cool_off = setup.settings.cool_off;
    let w = World::new(setup).await;
    let brief = w.send("Trouble: crash-always").await;
    w.until("the worker is held", |s| {
        worker(s).is_some_and(|a| retry(s, a).is_some())
    })
    .await;
    assert_eq!(settled_running(&w, 2).await, Some(2));
    let s = w.state();
    let (worker, task) = worker_task(&s);
    let crashed = Failure::ProcessExited { code: Some(4) };
    assert_eq!(
        ends(&s, worker),
        vec![LeaseState::Failed(crashed.clone()); 3],
        "no fourth connection while it is held"
    );
    assert!(!reported(&w, task), "a connection failing reports nothing");
    assert!(
        matches!(&s.task(task).unwrap().state,
            TaskState::Pending(a) | TaskState::InProgress(a) if a.assignee == worker),
        "the task stays with its worker, started or not"
    );
    let (job, due) = retry(&s, worker).unwrap();
    assert_eq!(due, w.clock.now() + cool_off);
    let stuck: Vec<_> = s
        .waiting()
        .into_iter()
        .filter(|i| i.agent() == Some(worker))
        .map(|i| i.kind)
        .collect();
    assert_eq!(
        stuck,
        vec![WaitingKind::Stuck {
            agent: worker,
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task: Some(task),
                last: crashed.clone(),
                retry_at: Some(due),
            },
        }]
    );
    let told: Vec<Failure> = delivered(&w, worker)
        .into_iter()
        .filter_map(|(_, what)| match what {
            InboxItem::TurnFailed {
                failure, task: t, ..
            } if t == Some(task) => Some(failure),
            _ => None,
        })
        .collect();
    assert_eq!(told, vec![crashed.clone(); 3]);
    let card = w.open_card(x100_core::fold::Key::ConnectionsFailed(worker));
    let ops = agent(&s, "Ops");
    assert!(
        delivered(&w, ops).iter().all(|(_, what)| !matches!(
            what,
            InboxItem::CouldNotStart { .. } | InboxItem::Report { .. }
        )),
        "its delegator hears nothing of connections that started"
    );

    w.orch
        .comment(
            w.project,
            Target::Task(task),
            "Go on now: the fault is mended.".into(),
            None,
            None,
        )
        .await
        .expect("the builder comments");
    w.until("the project lead has the report and finishes", |s| {
        matches!(s.task(brief).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let r = report(&s, task);
    assert_eq!(
        (r.outcome, r.summary.as_str()),
        (Outcome::Completed, "Done once told to go on.")
    );
    assert_eq!(ends(&s, worker).len(), 4);
    assert_eq!(
        s.job(job).map(|j| j.state),
        Some(JobState::Cancelled),
        "the retry is called off once something new tried it"
    );
    assert!(
        s.waiting().iter().all(|i| i.agent() != Some(worker)),
        "{:?}",
        s.waiting()
    );
    w.settled_card(&card, None, x100_core::need::How::Cleared);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_starts_never_accepted_while_the_daemon_runs_hold_the_worker_and_tell_its_delegator_once()
 {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Trouble: crash-unaccepted").await;
    w.until("the worker is held", |s| {
        worker(s).is_some_and(|a| retry(s, a).is_some())
    })
    .await;
    assert_eq!(settled_running(&w, 2).await, Some(2));
    let s = w.state();
    let (worker, task) = worker_task(&s);
    let crashed = Failure::ProcessExited { code: Some(5) };
    assert_eq!(
        ends(&s, worker),
        vec![LeaseState::Failed(crashed.clone()); 3],
        "each start that never took its prompt counts while the daemon runs"
    );
    let ops = agent(&s, "Ops");
    let could_not: Vec<_> = delivered(&w, ops)
        .into_iter()
        .filter(|(_, what)| matches!(what, InboxItem::CouldNotStart { task: t, .. } if *t == task))
        .collect();
    assert_eq!(
        could_not.len(),
        1,
        "its delegator is told once: {could_not:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_cannot_start_is_held_its_delegator_told_and_it_starts_once_mended() {
    let setup = Setup::new(SCRIPT);
    let cool_off = setup.settings.cool_off;
    let w = World::new(setup).await;
    let brief = w.send("Trouble: no-start").await;
    w.until("the worker is held", |s| {
        worker(s).is_some_and(|a| retry(s, a).is_some())
    })
    .await;
    assert_eq!(settled_running(&w, 2).await, Some(2));
    let s = w.state();
    let (worker, task) = worker_task(&s);
    let planted = task_worktree(&w.project_dir(), &s, worker, task);
    assert!(
        planted.is_file(),
        "the fault is in place: {}",
        planted.display()
    );
    let ends = ends(&s, worker);
    assert_eq!(ends.len(), 3, "no fourth connection while it is held");
    let LeaseState::Failed(refused) = ends[0].clone() else {
        panic!("its first connection failed: {:?}", ends[0]);
    };
    assert!(
        matches!(&refused, Failure::Error { provider: None, .. }),
        "{refused:?}"
    );
    assert_eq!(ends, vec![LeaseState::Failed(refused.clone()); 3]);
    assert!(!reported(&w, task), "a connection failing reports nothing");
    assert!(
        matches!(&s.task(task).unwrap().state,
            TaskState::Pending(a) | TaskState::InProgress(a) if a.assignee == worker),
        "the task stays with its worker, started or not"
    );
    let ops = agent(&s, "Ops");
    let to_ops: Vec<InboxItem> = delivered(&w, ops)
        .into_iter()
        .map(|(_, what)| what)
        .filter(|what| matches!(what, InboxItem::CouldNotStart { .. }))
        .collect();
    assert_eq!(
        to_ops,
        vec![InboxItem::CouldNotStart {
            agent: worker,
            task,
            failure: refused.clone(),
        }]
    );
    assert!(
        delivered(&w, worker)
            .iter()
            .all(|(_, what)| !matches!(what, InboxItem::TurnFailed { .. }))
    );
    let (job, due) = retry(&s, worker).unwrap();
    assert_eq!(due, w.clock.now() + cool_off);
    assert!(
        s.waiting().contains(&x100_core::fold::Waiting {
            kind: WaitingKind::Stuck {
                agent: worker,
                why: Stuck::ConnectionsFailed {
                    failures: 3,
                    task: Some(task),
                    last: refused,
                    retry_at: Some(due),
                },
            },
            since: w.clock.now(),
        }),
        "{:?}",
        s.waiting()
    );

    std::fs::remove_file(&planted).expect("the fault is mended");
    w.clock_to(due).await;
    w.until("the project lead has the report and finishes", |s| {
        matches!(s.task(brief).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let r = report(&s, task);
    assert_eq!(
        (r.outcome, r.summary.as_str()),
        (Outcome::Completed, "Started once mended.")
    );
    assert_eq!(s.agent(worker).unwrap().leases.len(), 4);
    assert_eq!(s.job(job).map(|j| j.state), Some(JobState::Done));
    assert!(s.waiting().iter().all(|i| i.agent() != Some(worker)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_never_reported_nor_waited_on_is_nudged_then_reported_failed() {
    let (w, brief) = delegate("never-finish").await;
    w.settle().await;
    let s = w.state();
    let (worker, task) = worker_task(&s);
    let nudges: Vec<u32> = w
        .log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Nudge { task: t, turns },
                        ..
                    },
            } if *agent == worker && *t == task => Some(*turns),
            _ => None,
        })
        .collect();
    assert_eq!(
        nudges,
        [1, 2],
        "two nudges, then the third turn gives it up"
    );
    assert_eq!(
        report(&s, task).outcome,
        Outcome::Failed(TaskFailure::NoProgress { turns: 3 })
    );
    let turns: u32 = s
        .agent(worker)
        .unwrap()
        .leases
        .iter()
        .map(|d| s.lease(*d).unwrap().turns)
        .sum();
    assert_eq!(turns, 3);
    assert!(reached_delegator(&w, task));
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_given_up_for_its_agent_has_its_saved_work_on_its_branch_before_the_review() {
    let (w, _brief) = delegate("save-then-stop").await;
    w.settle().await;
    let s = w.state();
    let (worker, task) = worker_task(&s);
    assert_eq!(
        report(&s, task).outcome,
        Outcome::Failed(TaskFailure::NoProgress { turns: 3 })
    );
    let log = w.log();
    let at = |found: &dyn Fn(&ProjectEvent) -> bool| log.iter().position(|e| found(&e.event));
    let committed = at(&|e| {
        matches!(e, ProjectEvent::CommitRecorded(r) if r.worker == worker && r.task == Some(task))
    })
    .expect("the worker's saved work is committed");
    let failed = at(&|e| {
        matches!(e, ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if *t == task)
    })
    .unwrap();
    let review = at(&|e| {
        matches!(e, ProjectEvent::RunOpened(r) if r.purpose == RunPurpose::Review && r.task == Some(task))
    })
    .expect("the failed report is reviewed");
    assert!(
        committed < failed && failed < review,
        "{committed} {failed} {review}"
    );
    let ProjectEvent::CommitRecorded(record) = &log[committed].event else {
        unreachable!()
    };
    let shown = std::process::Command::new("git")
        .args(["show", &format!("{}:saved.txt", record.hash.0)])
        .current_dir(w.project_dir())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&shown.stdout), "Half done.\n");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_report_its_review_accepts_lands_under_the_tasks_title_not_the_failure() {
    let (w, _brief) = delegate("save-then-stop").await;
    w.settle().await;
    let s = w.state();
    let (_, task) = worker_task(&s);
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    let code = x100_core::task_search::number_of(&s, task)
        .map(x100_core::task::task_code)
        .expect("a numbered task");
    let landed = std::process::Command::new("git")
        .args(["log", "-1", "--format=%B", "main"])
        .current_dir(w.project_dir())
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&landed.stdout);
    assert!(
        message.starts_with(&format!("{code}: save-then-stop\n\nCloses {code}\n")),
        "{message}"
    );
    assert!(!message.contains("stopped 3 times"), "{message}");
    w.finish().await;
}

async fn settled_running(w: &World, expected: usize) -> Option<usize> {
    let mut running = None;
    for _ in 0..200 {
        running = w.orch.leases_running(w.project).await;
        if running == Some(expected) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    running
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_is_crossed_off_the_process_list_before_its_end_is_logged() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    let (entered, forgetting) = mpsc::channel::<String>();
    let (go, held) = mpsc::channel::<()>();
    let entered = Mutex::new(entered);
    let held = Mutex::new(held);
    let mut setup = Setup::new(SCRIPT);
    setup.before_forget = Some(Arc::new(move |owner| {
        entered.lock().unwrap().send(owner.into()).unwrap();
        held.lock().unwrap().recv().unwrap();
    }));
    let w = World::new(setup).await;
    let log = w.store.log.clone();
    let done = Arc::new(AtomicBool::new(false));
    let checker = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut first_sights = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            loop {
                match forgetting.recv_timeout(Duration::from_millis(20)) {
                    Ok(owner) => {
                        if seen.insert(owner.clone()) {
                            let lease: x100_core::run::Lease = owner.parse().unwrap();
                            let state = log.with_state(|s| s.lease(lease).map(|d| d.state.clone()));
                            first_sights.push((owner, state));
                        }
                        go.send(()).unwrap();
                    }
                    Err(_) if done.load(Ordering::SeqCst) => return first_sights,
                    Err(_) => {}
                }
            }
        })
    };
    let brief = w.send("Trouble: crash-once").await;
    w.settle().await;
    let s = w.state();
    let (worker, _) = worker_task(&s);
    let crashed = s.agent(worker).unwrap().leases[0];
    assert!(matches!(
        s.lease(crashed).unwrap().state,
        LeaseState::Failed(_)
    ));
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
    done.store(true, Ordering::SeqCst);
    let first_sights = checker.join().unwrap();
    assert!(
        first_sights
            .iter()
            .any(|(owner, _)| *owner == crashed.to_string()),
        "the crashed connection was crossed off: {first_sights:?}"
    );
    let early: Vec<_> = first_sights
        .iter()
        .filter(|(_, state)| matches!(state, Some(LeaseState::Failed(_) | LeaseState::Ended(_))))
        .collect();
    assert!(
        early.is_empty(),
        "crossed off only after its end was logged: {early:?}"
    );
}
