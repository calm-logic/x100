//! A worker that manages no one is given no more tasks than it may run at once. Tech gives Coder,
//! with one slot, three features: the first is delivered, the others wait in Coder's queue with
//! nothing delivered and no branch made, and each is promoted, urgent first and then the one
//! queued first, as a report frees the slot. A restart loses no queued task and delivers none
//! twice, a discarded one frees and delivers nothing, a lead is given everything it is
//! delegated, a send-back is never held back, and the builder's stop of a task frees its slot
//! while a stop of the worker holds its queue. Every assertion reads the log.

mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::control::{Stop, StopTarget};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::task::{Opening, TaskEvent, TaskState};

const HEAD: &str = r#"
[harness]
name = "fake-queue"

[[model]]
model = "fake-queue"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Queue up" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Queue up three features", ask = "Ship A, B and C.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { call = { wait = { on = { report = "{{epic.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech has it.", done = 10 } } } },
]
"#;

/// Tech makes Coder, with one slot, and gives it A, B and C at the priorities `{A}`, `{B}` and
/// `{C}`, then `{THEN}`.
const DELEGATE: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Queue up" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes features, one at a time." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low", priority = "{A}" } }, save = "a" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low", priority = "{B}" } }, save = "b" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature C", ask = "Build C.", attachments = [] } }, effort = "low", priority = "{C}" } }, save = "c3" },
  {THEN}
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Coder has the features.", done = 30 } } } },
]
"#;

/// Tech leaves each report in review, and waits on a wake far off.
const TECH_WAITS: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Reports are in.", done = 50 } } } },
]
"#;

const CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "Done by Coder.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished it." } } },
]
"#;

/// Coder's turn on A writes a file and stops mid-command; a driver that takes A over reports it.
const CODER_STOPS_ON_A: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A after all." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "begun.txt", content = "A begun.\n" },
  { run = "sleep 600" },
]
"#;

/// Coder's turn on A ends waiting on a wake far off, so it is idle with A in progress.
const CODER_WAITS_ON_A: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "begun.txt", content = "A begun.\n" },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "A waits.", done = 10 } } } },
]
"#;

fn script(priorities: [&str; 3], then: &str, coder: &str) -> String {
    let delegate = DELEGATE
        .replace("{A}", priorities[0])
        .replace("{B}", priorities[1])
        .replace("{C}", priorities[2])
        .replace("{THEN}", then);
    format!("{HEAD}{delegate}{TECH_WAITS}{coder}{CODER}")
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn features(s: &ProjectState) -> [TaskId; 3] {
    ["Feature A", "Feature B", "Feature C"].map(|t| task_titled(s, t).expect(t))
}

fn reported(s: &ProjectState, title: &str) -> bool {
    task_titled(s, title)
        .and_then(|t| s.task(t))
        .is_some_and(|t| {
            matches!(
                t.state,
                TaskState::InReview(..) | TaskState::Promoting(..) | TaskState::Done(..)
            )
        })
}

fn state_of(s: &ProjectState, task: TaskId) -> &'static str {
    s.task(task).map_or("missing", |t| t.state.name())
}

/// The tasks delivered to `agent` as tasks to do, each with the place of its delivery in the log.
fn deliveries(log: &[Envelope<ProjectEvent>], agent: AgentId) -> Vec<(u64, TaskId)> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent: to,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Task { task },
                        ..
                    },
            } if *to == agent => Some((e.seq.0, *task)),
            _ => None,
        })
        .collect()
}

fn delivered_tasks(log: &[Envelope<ProjectEvent>], agent: AgentId) -> Vec<TaskId> {
    deliveries(log, agent).into_iter().map(|(_, t)| t).collect()
}

/// Where in the log each event of `task` that `pick` picks is.
fn task_events(
    log: &[Envelope<ProjectEvent>],
    task: TaskId,
    pick: impl Fn(&TaskEvent) -> bool,
) -> Vec<u64> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Task { task: t, event } if *t == task && pick(event) => Some(e.seq.0),
            _ => None,
        })
        .collect()
}

fn promotions(log: &[Envelope<ProjectEvent>], task: TaskId) -> Vec<u64> {
    task_events(log, task, |e| matches!(e, TaskEvent::Promoted))
}

fn reports(log: &[Envelope<ProjectEvent>], task: TaskId) -> Vec<u64> {
    task_events(log, task, |e| matches!(e, TaskEvent::Reported(_)))
}

fn opened_queued(log: &[Envelope<ProjectEvent>], task: TaskId) -> bool {
    log.iter().any(|e| {
        matches!(&e.event, ProjectEvent::TaskOpened { task: t, opening: Opening::Queued(_) }
            if t.id == task)
    })
}

/// Each promotion is appended with the delivery it makes, the one right after the other.
fn promoted_with_its_delivery(log: &[Envelope<ProjectEvent>], agent: AgentId, task: TaskId) {
    let promoted = promotions(log, task);
    assert_eq!(promoted.len(), 1, "{task} is promoted once: {promoted:?}");
    let delivered: Vec<u64> = deliveries(log, agent)
        .into_iter()
        .filter(|(_, t)| *t == task)
        .map(|(seq, _)| seq)
        .collect();
    assert_eq!(
        delivered,
        [promoted[0] + 1],
        "{task} is delivered once, with its promotion"
    );
}

/// Coder is given A, B and C at `priorities` and reports each; returns them and Coder.
async fn three_in_turn(priorities: [&str; 3]) -> (World, AgentId, [TaskId; 3]) {
    let w = World::new(Setup::new(&script(priorities, "", ""))).await;
    w.send("Queue up three features").await;
    w.until("Coder reported all three", |s| {
        reported(s, "Feature A") && reported(s, "Feature B") && reported(s, "Feature C")
    })
    .await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    (w, coder, features(&s))
}

/// The first is delivered at once; the other two wait, and as each report frees the slot the
/// next is promoted, in the order they were queued.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_slot_worker_given_three_tasks_is_given_one_and_the_rest_in_turn_as_it_reports() {
    let (w, coder, [a, b, c]) = three_in_turn(["normal", "normal", "normal"]).await;
    let log = w.log();
    assert_eq!(
        delivered_tasks(&log, coder),
        [a, b, c],
        "one at a time, in order"
    );
    assert!(!opened_queued(&log, a), "A had the free slot");
    assert!(
        opened_queued(&log, b) && opened_queued(&log, c),
        "B and C waited"
    );
    promoted_with_its_delivery(&log, coder, b);
    promoted_with_its_delivery(&log, coder, c);
    assert!(promotions(&log, a).is_empty(), "A was never queued");
    assert!(
        promotions(&log, b)[0] > reports(&log, a)[0],
        "B waits for A's report"
    );
    assert!(
        promotions(&log, c)[0] > reports(&log, b)[0],
        "C waits for B's report"
    );
    // A queued task has no branch until it is promoted: Coder's driver for it makes it.
    let s = w.state();
    assert!(s.task_branches(c).all(|br| br.worker == coder));
    w.finish().await;
}

/// C, urgent and queued last, goes before B, queued first but marked later.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_task_of_a_higher_priority_is_promoted_before_one_queued_earlier() {
    let (w, coder, [a, b, c]) = three_in_turn(["normal", "later", "urgent"]).await;
    let log = w.log();
    assert_eq!(delivered_tasks(&log, coder), [a, c, b], "urgent C before B");
    assert!(promotions(&log, c)[0] > reports(&log, a)[0]);
    assert!(promotions(&log, b)[0] > reports(&log, c)[0]);
    w.finish().await;
}

/// Waits until Coder has begun A, which it does not finish before the test acts.
async fn coder_begun_on_a(w: &World) -> (AgentId, [TaskId; 3]) {
    let begun = |s: &ProjectState| {
        let (Some(a), Some(coder)) = (
            task_titled(s, "Feature A"),
            s.agents().find(|x| x.role == "Coder").map(|x| x.id),
        ) else {
            return false;
        };
        let git = x100_store::Git::new(s.project().unwrap().code_dir.clone().unwrap());
        git.task_worktree_path(coder, a).join("begun.txt").exists()
    };
    // The file is written with nothing in the log after it, so it is looked for, not followed.
    let since = std::time::Instant::now();
    while !begun(&w.state()) {
        assert!(
            since.elapsed() < std::time::Duration::from_secs(60),
            "Coder never began A\n{}",
            w.summary()
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let s = w.state();
    (agent(&s, "Coder"), features(&s))
}

/// A daemon that stops while Coder works on A, with B and C queued, takes A up again, and B and
/// C still come once each.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_mid_queue_loses_no_queued_task_and_delivers_none_twice() {
    let script = script(["normal", "normal", "normal"], "", CODER_STOPS_ON_A);
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    let (coder, [a, b, c]) = coder_begun_on_a(&w).await;
    assert_eq!(
        [state_of(&w.state(), b), state_of(&w.state(), c)],
        ["Queued", "Queued"]
    );
    w.restart().await;
    w.until("Coder reported all three", |s| {
        reported(s, "Feature A") && reported(s, "Feature B") && reported(s, "Feature C")
    })
    .await;
    let log = w.log();
    assert_eq!(
        delivered_tasks(&log, coder),
        [a, b, c],
        "each once, in order"
    );
    promoted_with_its_delivery(&log, coder, b);
    promoted_with_its_delivery(&log, coder, c);
    w.finish().await;
}

/// A daemon that appended what freed a slot and stopped before the promotion after it promotes
/// when the project attaches again: here the builder's stop of A, written as the daemon stopped
/// while Coder waited with nothing running, so nothing else is appended when it starts again.
#[tokio::test(flavor = "multi_thread")]
async fn a_slot_freed_just_before_a_daemon_stopped_is_filled_when_it_starts_again() {
    let script = script(["normal", "normal", "normal"], "", CODER_WAITS_ON_A);
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    w.until("Coder waits with A in progress", |s| {
        s.agents()
            .find(|x| x.role == "Coder")
            .is_some_and(|c| !c.waits.is_empty())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    let [a, b, c] = features(&s);
    assert_eq!([state_of(&s, b), state_of(&s, c)], ["Queued", "Queued"]);
    w.restart_with(|store| {
        let stop = Stop {
            target: StopTarget::Task(a),
            agents: vec![coder],
            tasks: vec![a],
        };
        store
            .log
            .append(Actor::Builder, ProjectEvent::Stopped(stop))
            .expect("the stop is written");
    })
    .await;
    w.until("B is promoted", |s| {
        s.task(b)
            .is_some_and(|t| matches!(t.state, TaskState::InProgress(_)))
    })
    .await;
    let log = w.log();
    promoted_with_its_delivery(&log, coder, b);
    let s = w.state();
    assert_eq!(state_of(&s, c), "Queued", "B has the slot A's stop freed");
    assert_eq!(s.queue(coder), [c]);
    w.finish().await;
}

/// Tech discards B while it waits: nothing is delivered for it, and the slot A holds stays A's.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_task_discarded_frees_nothing_and_is_never_delivered() {
    let discard = r#"{ call = { discard_task = { task = "{{b.task}}", reason = "Not needed after all." } } },"#;
    let w = World::new(Setup::new(&script(
        ["normal", "normal", "normal"],
        discard,
        "",
    )))
    .await;
    w.send("Queue up three features").await;
    w.until("Coder reported A and C", |s| {
        reported(s, "Feature A") && reported(s, "Feature C")
    })
    .await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    let [a, b, c] = features(&s);
    assert_eq!(state_of(&s, b), "Discarded");
    let log = w.log();
    assert_eq!(
        delivered_tasks(&log, coder),
        [a, c],
        "B never reached Coder"
    );
    let discarded = task_events(&log, b, |e| matches!(e, TaskEvent::Discarded { .. }))[0];
    assert!(promotions(&log, b).is_empty());
    assert!(
        promotions(&log, c)[0] > reports(&log, a)[0],
        "C waits for A's report, not for B's discard at {discarded}"
    );
    w.finish().await;
}

/// A lead holds its task while it waits on the work it gave out, so it is never queued.
const LEAD: &str = r#"
[harness]
name = "fake-queue"

[[model]]
model = "fake-queue"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Two for Tech" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "First for Tech", ask = "One.", attachments = [] } }, effort = "medium" } }, save = "one" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Second for Tech", ask = "Two.", attachments = [] } }, effort = "medium" } }, save = "two" },
  { call = { wait = { on = { report = "{{one.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech has both.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "Holding it.", done = 10 } } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_given_a_second_task_while_it_holds_one_is_given_it() {
    let w = World::new(Setup::new(LEAD)).await;
    w.send("Two for Tech").await;
    w.until("Tech holds both", |s| {
        ["First for Tech", "Second for Tech"].iter().all(|t| {
            task_titled(s, t)
                .and_then(|t| s.task(t))
                .is_some_and(|t| matches!(t.state, TaskState::InProgress(_)))
        })
    })
    .await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let (one, two) = (
        task_titled(&s, "First for Tech").unwrap(),
        task_titled(&s, "Second for Tech").unwrap(),
    );
    let log = w.log();
    assert!(!opened_queued(&log, one) && !opened_queued(&log, two));
    let given = delivered_tasks(&log, tech);
    assert!(given.contains(&one) && given.contains(&two), "{given:?}");
    assert_eq!(s.slots(tech).map(|x| x.active), Some(2));
    w.finish().await;
}

/// Tech sends A back once B has the slot, so Coder holds two with one slot. C waits until both
/// are reported: one report leaves Coder at its limit, not under it.
const SEND_BACK: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on Feature A: completed" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Once more." } } } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "A is back with Coder.", done = 40 } } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_send_back_past_the_limit_is_given_and_holds_the_queue_until_the_worker_is_under_it() {
    let script = format!(
        "{HEAD}{}{SEND_BACK}{TECH_WAITS}{CODER}",
        DELEGATE
            .replace("{A}", "normal")
            .replace("{B}", "normal")
            .replace("{C}", "normal")
            .replace("{THEN}", "")
    );
    let w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    w.until("Coder reported all three, A twice", |s| {
        reported(s, "Feature B")
            && reported(s, "Feature C")
            && task_titled(s, "Feature A")
                .and_then(|t| s.task(t))
                .is_some_and(|t| t.send_backs == 1 && matches!(t.state, TaskState::InReview(..)))
    })
    .await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    let [a, b, c] = features(&s);
    let log = w.log();
    let sent_back = task_events(&log, a, |e| {
        matches!(
            e,
            TaskEvent::Reviewed(x100_core::task::Verdict::SendBack { .. })
        )
    })[0];
    assert!(
        sent_back > promotions(&log, b)[0],
        "A went back after B had the slot"
    );
    let a_reports = reports(&log, a);
    assert_eq!(a_reports.len(), 2);
    let last_of_two = a_reports[1].max(reports(&log, b)[0]);
    let first_of_two = a_reports[1].min(reports(&log, b)[0]);
    let c_promoted = promotions(&log, c)[0];
    assert!(
        c_promoted > last_of_two,
        "C waits for both: reported at {first_of_two} and {last_of_two}, C promoted at \
         {c_promoted}"
    );
    promoted_with_its_delivery(&log, coder, c);
    w.finish().await;
}

/// The builder stops A while Coder works on it: a stopped task holds no slot, so B is promoted.
#[tokio::test(flavor = "multi_thread")]
async fn the_builders_stop_of_a_task_frees_its_slot_for_the_next_queued_task() {
    let script = script(["normal", "normal", "normal"], "", CODER_STOPS_ON_A);
    let w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    let (coder, [a, b, c]) = coder_begun_on_a(&w).await;
    w.orch
        .stop(w.project, StopTarget::Task(a))
        .await
        .expect("A is stopped");
    w.until("B is promoted", |s| {
        s.task(b)
            .is_some_and(|t| matches!(t.state, TaskState::InProgress(_)))
    })
    .await;
    let log = w.log();
    let stopped = log
        .iter()
        .find(|e| matches!(e.event, ProjectEvent::Stopped(_)))
        .map(|e| e.seq.0)
        .unwrap();
    promoted_with_its_delivery(&log, coder, b);
    assert!(promotions(&log, b)[0] > stopped);
    let s = w.state();
    assert_eq!(state_of(&s, c), "Queued");
    let slots = s.slots(coder).unwrap();
    assert_eq!((slots.active, slots.stopped, slots.queued), (1, 1, 1));
    assert_eq!(slots.words(), "1 of 1 active, 1 stopped, 1 queued");
    w.finish().await;
}

/// The builder stops Coder itself: nothing is promoted to it, and once it is started again A has
/// its slot back, so B waits for A's report.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_of_the_worker_holds_its_queue() {
    let script = script(["normal", "normal", "normal"], "", CODER_STOPS_ON_A);
    let w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    let (coder, [a, b, _]) = coder_begun_on_a(&w).await;
    w.orch
        .stop(w.project, StopTarget::Agent(coder))
        .await
        .expect("Coder is stopped");
    let s = w.state();
    assert_eq!(
        state_of(&s, b),
        "Queued",
        "a stopped worker is given nothing"
    );
    assert!(promotions(&w.log(), b).is_empty());
    w.orch
        .start_again(w.project, StopTarget::Agent(coder))
        .await
        .expect("Coder is started again");
    w.until("A and B are reported", |s| {
        reported(s, "Feature A") && reported(s, "Feature B")
    })
    .await;
    let log = w.log();
    let started_again = log
        .iter()
        .find(|e| matches!(e.event, ProjectEvent::StartedAgain { .. }))
        .map(|e| e.seq.0)
        .unwrap();
    assert!(reports(&log, a)[0] > started_again);
    assert!(
        promotions(&log, b)[0] > reports(&log, a)[0],
        "B waits for A's report"
    );
    promoted_with_its_delivery(&log, coder, b);
    w.finish().await;
}
