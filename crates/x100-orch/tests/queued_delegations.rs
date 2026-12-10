mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::control::{Stop, StopTarget};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::task::{TaskEvent, TaskState};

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
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Queue up" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Queue up three features", ask = "Ship A, B and C.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech has it.", done = 10 } } } },
]
"#;

const DELEGATE: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Queue up" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low", priority = "{A}" } }, save = "a" },
  { call = { delegate = { name = "Spare", task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low", priority = "{B}" } }, save = "b" },
  { call = { reassign_task = { task = "{{b.task}}", to = "{{a.agent}}" } } },
  { call = { delegate = { name = "Spare", task = { new = { title = "Feature C", ask = "Build C.", attachments = [] } }, effort = "low", priority = "{C}" } }, save = "c3" },
  { call = { reassign_task = { task = "{{c3.task}}", to = "{{a.agent}}" } } },
  {THEN}
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has the features.", done = 30 } } } },
]
"#;

const TECH_WAITS: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Reports are in.", done = 50 } } } },
]
"#;

const SPARE: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Spare\n" }
repeat = true
steps = [{ text = "Tech gave this to Coder." }]
"#;

const CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "Done by Coder.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished it." } } },
]
"#;

const CODER_STOPS_ON_A: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A after all." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "begun.txt", content = "A begun.\n" },
  { run = "sleep 600" },
]
"#;

const CODER_WAITS_ON_A: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "begun.txt", content = "A begun.\n" },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "A waits.", done = 10 } } } },
]
"#;

fn script(priorities: [&str; 3], then: &str, coder: &str) -> String {
    let delegate = DELEGATE
        .replace("{A}", priorities[0])
        .replace("{B}", priorities[1])
        .replace("{C}", priorities[2])
        .replace("{THEN}", then);
    format!("{HEAD}{delegate}{TECH_WAITS}{SPARE}{coder}{CODER}")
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
        .is_some_and(|t| matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)))
}

fn state_of(s: &ProjectState, task: TaskId) -> &'static str {
    s.task(task).map_or("missing", |t| t.state.name())
}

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
    let given = task_events(log, task, |e| matches!(e, TaskEvent::Reassigned { .. }))
        .last()
        .copied()
        .unwrap_or(0);
    task_events(log, task, |e| matches!(e, TaskEvent::Scheduled))
        .into_iter()
        .filter(|seq| *seq > given)
        .collect()
}

fn reports(log: &[Envelope<ProjectEvent>], task: TaskId) -> Vec<u64> {
    task_events(log, task, |e| matches!(e, TaskEvent::Reported(_)))
}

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_one_slot_worker_given_three_tasks_is_given_one_and_the_rest_in_turn_as_it_reports() {
    let (w, coder, [a, b, c]) = three_in_turn(["normal", "normal", "normal"]).await;
    let log = w.log();
    assert_eq!(
        delivered_tasks(&log, coder),
        [a, b, c],
        "one at a time, in order"
    );
    promoted_with_its_delivery(&log, coder, a);
    promoted_with_its_delivery(&log, coder, b);
    promoted_with_its_delivery(&log, coder, c);
    assert!(
        promotions(&log, b)[0] > reports(&log, a)[0],
        "B waits for A's report"
    );
    assert!(
        promotions(&log, c)[0] > reports(&log, b)[0],
        "C waits for B's report"
    );
    let s = w.state();
    assert!(s.task_branches(c).all(|br| br.worker == coder));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pending_task_of_a_higher_priority_is_started_before_one_assigned_earlier() {
    let (w, coder, [a, b, c]) = three_in_turn(["normal", "later", "urgent"]).await;
    let log = w.log();
    assert_eq!(delivered_tasks(&log, coder), [a, c, b], "urgent C before B");
    assert!(promotions(&log, c)[0] > reports(&log, a)[0]);
    assert!(promotions(&log, b)[0] > reports(&log, c)[0]);
    w.finish().await;
}

async fn coder_begun_on_a(w: &World) -> (AgentId, [TaskId; 3]) {
    let begun = |s: &ProjectState| {
        let (Some(a), Some(coder)) = (
            task_titled(s, "Feature A"),
            s.agents().find(|x| x.name == "Coder").map(|x| x.id),
        ) else {
            return false;
        };
        let git = x100_store::Git::new(s.project().unwrap().code_dir.clone().unwrap());
        git.task_worktree_path(coder, a).join("begun.txt").exists()
    };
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_mid_queue_loses_no_queued_task_and_delivers_none_twice() {
    let script = script(["normal", "normal", "normal"], "", CODER_STOPS_ON_A);
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    let (coder, [a, b, c]) = coder_begun_on_a(&w).await;
    assert_eq!(
        [state_of(&w.state(), b), state_of(&w.state(), c)],
        ["Pending", "Pending"]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slot_freed_just_before_a_daemon_stopped_is_filled_when_it_starts_again() {
    let script = script(["normal", "normal", "normal"], "", CODER_WAITS_ON_A);
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    w.until("Coder waits with A in progress", |s| {
        s.agents()
            .find(|x| x.name == "Coder")
            .is_some_and(|c| !c.waits.is_empty())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    let [a, b, c] = features(&s);
    assert_eq!([state_of(&s, b), state_of(&s, c)], ["Pending", "Pending"]);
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
    w.until("Coder is started on B", |s| {
        s.task(b).is_some_and(|t| t.scheduled == Some(coder))
    })
    .await;
    let log = w.log();
    promoted_with_its_delivery(&log, coder, b);
    let s = w.state();
    assert_eq!(state_of(&s, c), "Pending", "B has the room A's stop freed");
    assert_ne!(s.task(c).unwrap().scheduled, Some(coder));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pending_task_cancelled_frees_nothing_and_is_never_delivered() {
    let discard = r#"{ call = { cancel_task = { task = "{{b.task}}", reason = "Not needed after all." } } },"#;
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
    assert_eq!(state_of(&s, b), "Cancelled");
    let log = w.log();
    assert_eq!(
        delivered_tasks(&log, coder),
        [a, c],
        "B never reached Coder"
    );
    let discarded = task_events(&log, b, |e| matches!(e, TaskEvent::Cancelled { .. }))[0];
    assert!(promotions(&log, b).is_empty());
    assert!(
        promotions(&log, c)[0] > reports(&log, a)[0],
        "C waits for A's report, not for B's cancel at {discarded}"
    );
    w.finish().await;
}

const DELEGATOR: &str = r#"
[harness]
name = "fake-queue"

[[model]]
model = "fake-queue"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Two for Tech" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "First for Tech", ask = "One.", attachments = [] } }, effort = "medium" } }, save = "one" },
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Give Tech the second." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech has the first.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Give Tech the second." }
steps = [
  { call = { delegate = { name = "Spare", task = { new = { title = "Second for Tech", ask = "Two.", attachments = [] } }, effort = "medium" } }, save = "two" },
  { call = { reassign_task = { task = "{{two.task}}", to = "{{one.agent}}" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech has both.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: First for Tech" }
steps = [
  { call = { delegate = { name = "Helper", task = { new = { title = "Under the first", ask = "Help.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Helper has it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Second for Tech" }
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Holding it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Helper\n" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Helping.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Spare\n" }
repeat = true
steps = [{ text = "The lead gave this to Tech." }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegator_whose_task_waits_on_its_child_is_started_on_a_second_task() {
    let w = World::new(Setup::new(DELEGATOR)).await;
    w.send("Two for Tech").await;
    w.until("Tech's first task waits on Helper", |s| {
        task_titled(s, "Under the first")
            .and_then(|t| s.task(t))
            .is_some_and(|t| matches!(t.state, TaskState::InProgress(_)))
    })
    .await;
    w.settle().await;
    let tech = agent(&w.state(), "Tech");
    assert_eq!(w.state().slots(tech).map(|x| x.active), Some(0));
    w.clock_to(START + HOUR).await;
    w.until("Tech holds both", |s| {
        ["First for Tech", "Second for Tech"].iter().all(|t| {
            task_titled(s, t)
                .and_then(|t| s.task(t))
                .is_some_and(|t| matches!(t.state, TaskState::InProgress(_)))
        })
    })
    .await;
    let s = w.state();
    let two = task_titled(&s, "Second for Tech").unwrap();
    let log = w.log();
    promoted_with_its_delivery(&log, tech, two);
    assert_eq!(s.slots(tech).map(|x| x.active), Some(1));
    w.finish().await;
}

const SEND_BACK: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A report on Feature A: completed" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Once more." } } } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "A is back with Coder.", done = 40 } } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changes_requested_are_given_past_the_limit_and_count_as_in_review() {
    let script = format!(
        "{HEAD}{}{SEND_BACK}{TECH_WAITS}{SPARE}{CODER}",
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
    assert_eq!(reports(&log, a).len(), 2);
    let given_back = deliveries(&log, coder)
        .into_iter()
        .find(|(seq, t)| *t == a && *seq > sent_back)
        .map(|(seq, _)| seq)
        .expect("A went back to Coder");
    assert!(given_back < reports(&log, b)[0], "not held back behind B");
    let c_promoted = promotions(&log, c)[0];
    assert!(
        c_promoted > reports(&log, b)[0],
        "C waits for B's report, which frees the one In progress"
    );
    promoted_with_its_delivery(&log, coder, c);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builders_stop_of_a_task_frees_its_slot_for_the_next_queued_task() {
    let script = script(["normal", "normal", "normal"], "", CODER_STOPS_ON_A);
    let w = World::new(Setup::new(&script)).await;
    w.send("Queue up three features").await;
    let (coder, [a, b, c]) = coder_begun_on_a(&w).await;
    w.orch
        .stop(w.project, StopTarget::Task(a))
        .await
        .expect("A is stopped");
    w.until("Coder is started on B", |s| {
        s.task(b).is_some_and(|t| t.scheduled == Some(coder))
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
    assert_eq!(state_of(&s, c), "Pending");
    let slots = s.slots(coder).unwrap();
    assert_eq!((slots.active, slots.stopped, slots.queued), (1, 1, 1));
    assert_eq!(slots.words(), "1 in progress, 1 stopped, 1 pending");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
        "Pending",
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
