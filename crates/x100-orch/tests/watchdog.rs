mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::control::{Stop, StopTarget};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::Actor;
use x100_core::stuck::StuckWork;
use x100_core::task::TaskState;
use x100_core::time::Timestamp;

const RENUDGE: Duration = Duration::from_secs(4 * 3600);
const MINUTE: Duration = Duration::from_secs(60);

const HEAD: &str = r#"
[harness]
name = "fake-watchdog"

[[model]]
model = "fake-watchdog"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Queue up" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Queue up three features", ask = "Ship A, B and C.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech has it.", done = 10 } } } },
]

# Told of stuck work, Tech waits again on a wake far off.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Work under you is stuck" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Heard.", done = 40 } } } },
]
"#;

const DELEGATE: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Queue up" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes features, one at a time." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low", priority = "{A}" } }, save = "a" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low", priority = "{B}" } }, save = "b" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature C", ask = "Build C.", attachments = [] } }, effort = "low", priority = "{C}" } }, save = "c3" },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Hire a tester." } } } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has the features.", done = 30 } } } },
]

# Two hours in, Tech makes Tester, with one slot, and gives it D and E.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Hire a tester." }
steps = [
  { call = { create_worker = { role = "Tester", charter = "Tests features, one at a time." } }, save = "t" },
  { call = { delegate = { to = { child = "{{t.agent}}" }, task = { new = { title = "Feature D", ask = "Test D.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{t.agent}}" }, task = { new = { title = "Feature E", ask = "Test E.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tester has D and E.", done = 40 } } } },
]
"#;

const HOLD: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "A waits.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tester\n", input_contains = "A task for you: Feature D" }
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "D waits.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished it." } } },
]
"#;

const REPORTS: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature C" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = { failed = { reason = "C needs a decision." } }, summary = "Stopped at C." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished it." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Reports are in.", done = 50 } } } },
]
"#;

const FLOWING: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "Done by Coder.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished it." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tester\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "Done by Tester.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Tester finished it." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Accepted.", done = 50 } } } },
]
"#;

fn script(priorities: [&str; 3], rest: &str) -> String {
    let delegate = DELEGATE
        .replace("{A}", priorities[0])
        .replace("{B}", priorities[1])
        .replace("{C}", priorities[2]);
    format!("{HEAD}{delegate}{rest}")
}

fn setup(script: &str) -> Setup<'_> {
    let mut setup = Setup::new(script);
    setup.settings.stuck_review_after = HOUR;
    setup.settings.stuck_queue_after = HOUR;
    setup.settings.stuck_connection_after = HOUR;
    setup.settings.stuck_renudge_after = RENUDGE;
    setup
}

fn task_titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .expect(title)
}

fn told(log: &[Envelope<ProjectEvent>], agent: AgentId) -> Vec<InboxItem> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent: to,
                event:
                    AgentEvent::Delivered {
                        what: what @ InboxItem::Stuck { .. },
                        ..
                    },
            } if *to == agent => Some(what.clone()),
            _ => None,
        })
        .collect()
}

fn all_told(log: &[Envelope<ProjectEvent>]) -> usize {
    log.iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Agent {
                    event: AgentEvent::Delivered {
                        what: InboxItem::Stuck { .. },
                        ..
                    },
                    ..
                }
            )
        })
        .count()
}

fn ticks(s: &ProjectState) -> Vec<Timestamp> {
    s.jobs()
        .filter_map(|j| match (&j.job.does, j.state) {
            (ProjectJob::Routine(ProjectRoutine::Watchdog), JobState::Scheduled { due, .. }) => {
                Some(due)
            }
            _ => None,
        })
        .collect()
}

async fn queued(priorities: [&str; 3]) -> (World, AgentId, AgentId, [TaskId; 3]) {
    let script = script(priorities, HOLD);
    let w = World::new(setup(&script)).await;
    w.send("Queue up three features").await;
    w.until("Coder waits with A in progress", |s| {
        s.agents()
            .find(|x| x.role == "Coder")
            .is_some_and(|c| !c.waits.is_empty())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let abc = ["Feature A", "Feature B", "Feature C"].map(|t| task_titled(&s, t));
    assert_eq!(
        abc.map(|t| s.task(t).unwrap().state.name()),
        ["InProgress", "Pending", "Pending"]
    );
    (w, agent(&s, "Tech"), agent(&s, "Coder"), abc)
}

async fn until_told(w: &World, agent: AgentId, n: usize) {
    let (_, mut events) = w.store.log.snapshot_and_follow();
    loop {
        if told(&w.log(), agent).len() >= n {
            return;
        }
        match tokio::time::timeout(WAIT, events.recv()).await {
            Ok(Some(_)) => {}
            _ => panic!(
                "timed out waiting until {n} nudge(s) reach the manager\n{}",
                w.summary()
            ),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_stuck_in_a_full_workers_queue_is_told_to_its_manager_with_depth_wait_and_order() {
    let (w, tech, coder, [_, b, c]) = queued(["normal", "later", "urgent"]).await;
    assert!(told(&w.log(), tech).is_empty(), "nothing is stuck yet");
    assert_eq!(
        ticks(&w.state()),
        [START + HOUR],
        "one tick, when the queue would be stuck"
    );
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    assert_eq!(
        told(&w.log(), tech),
        [InboxItem::Stuck {
            at: START + HOUR,
            work: vec![StuckWork::Queue {
                worker: coder,
                tasks: vec![c, b],
                since: START,
            }]
        }]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reports_left_in_review_are_told_most_urgent_first() {
    let script = script(["later", "urgent", "normal"], REPORTS);
    let w = World::new(setup(&script)).await;
    w.send("Queue up three features").await;
    w.until("Coder reported all three", |s| {
        ["Feature A", "Feature B", "Feature C"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::InReview(..)))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (tech, [a, b, c]) = (
        agent(&s, "Tech"),
        ["Feature A", "Feature B", "Feature C"].map(|t| task_titled(&s, t)),
    );
    assert!(told(&w.log(), tech).is_empty());
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    let review = |task, failed| StuckWork::Review {
        task,
        failed,
        since: START,
    };
    assert_eq!(
        told(&w.log(), tech),
        [InboxItem::Stuck {
            at: START + HOUR,
            work: vec![review(b, false), review(c, true), review(a, false)]
        }]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unchanged_set_is_not_told_again_within_the_window() {
    let (w, tech, _, _) = queued(["normal", "normal", "normal"]).await;
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    w.settle().await;
    assert_eq!(
        ticks(&w.state()),
        [START + HOUR + RENUDGE],
        "the next tick is when the window ends"
    );
    let early = START + HOUR + Duration::from_secs(1800);
    w.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id: JobId::from_u128(77),
                when: Schedule::Once { at: early },
                does: ProjectJob::Routine(ProjectRoutine::Watchdog),
            }),
        )
        .unwrap();
    w.clock_to(early).await;
    w.settle().await;
    assert!(
        w.state()
            .job(JobId::from_u128(77))
            .is_some_and(|j| j.state == JobState::Done),
        "the tick in the window fired"
    );
    assert_eq!(told(&w.log(), tech).len(), 1, "not told again");
    w.clock_to(START + HOUR + RENUDGE).await;
    until_told(&w, tech, 2).await;
    let told = told(&w.log(), tech);
    let work = |i: &InboxItem| match i {
        InboxItem::Stuck { work, .. } => work.clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        work(&told[1]),
        work(&told[0]),
        "the same set, told again after the window"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_piece_of_stuck_work_is_told_at_once_with_the_rest() {
    let (w, tech, coder, [_, b, c]) = queued(["normal", "normal", "urgent"]).await;
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    let hired = START + 2 * HOUR;
    w.clock_to(hired).await;
    w.until("Tester waits with D in progress", |s| {
        s.agents()
            .find(|x| x.role == "Tester")
            .is_some_and(|t| !t.waits.is_empty())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (tester, e) = (agent(&s, "Tester"), task_titled(&s, "Feature E"));
    assert_eq!(told(&w.log(), tech).len(), 1);
    w.clock_to(hired + HOUR).await;
    until_told(&w, tech, 2).await;
    assert_eq!(
        told(&w.log(), tech)[1],
        InboxItem::Stuck {
            at: hired + HOUR,
            work: vec![
                StuckWork::Queue {
                    worker: coder,
                    tasks: vec![c, b],
                    since: START,
                },
                StuckWork::Queue {
                    worker: tester,
                    tasks: vec![e],
                    since: hired,
                },
            ]
        },
        "urgent C's queue first"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_tells_nobody_again_and_promotes_what_a_slot_freed_meanwhile() {
    let (mut w, tech, coder, [a, b, c]) = queued(["normal", "normal", "urgent"]).await;
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    w.settle().await;
    w.restart().await;
    w.settle().await;
    assert_eq!(
        ticks(&w.state()),
        [START + HOUR + RENUDGE],
        "one tick, when the window ends"
    );
    w.clock_to(START + 90 * MINUTE).await;
    w.settle().await;
    assert_eq!(told(&w.log(), tech).len(), 1, "nobody is told again");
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
    w.until("Coder is started on C", |s| {
        s.task(c).is_some_and(|t| t.scheduled == Some(coder))
    })
    .await;
    let s = w.state();
    assert!(s.queue(coder).contains(&b));
    assert_eq!(s.task(b).unwrap().scheduled, None);
    assert_eq!(told(&w.log(), tech).len(), 1, "B alone is no new set");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_project_schedules_no_tick() {
    let (w, tech, _, _) = queued(["normal", "normal", "normal"]).await;
    assert_eq!(ticks(&w.state()), [START + HOUR]);
    w.orch.pause(w.project).await.unwrap();
    assert!(ticks(&w.state()).is_empty(), "{:?}", ticks(&w.state()));
    w.clock_to(START + 3 * HOUR).await;
    w.settle().await;
    assert!(ticks(&w.state()).is_empty());
    assert!(
        told(&w.log(), tech).is_empty(),
        "nothing is told in a pause"
    );
    w.orch.resume(w.project).await.unwrap();
    assert_eq!(ticks(&w.state()), [START + 3 * HOUR], "due at once");
    w.clock_to(START + 3 * HOUR + Duration::from_secs(1)).await;
    until_told(&w, tech, 1).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_told_when_nothing_is_stuck() {
    let script = script(["normal", "normal", "normal"], FLOWING);
    let w = World::new(setup(&script)).await;
    w.send("Queue up three features").await;
    w.until("Tech accepted all three", |s| {
        ["Feature A", "Feature B", "Feature C"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::Done(..)))
        })
    })
    .await;
    w.settle().await;
    assert!(ticks(&w.state()).is_empty(), "{:?}", ticks(&w.state()));
    w.clock_to(START + 24 * HOUR).await;
    w.until("Tech accepted D and E", |s| {
        ["Feature D", "Feature E"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::Done(..)))
        })
    })
    .await;
    w.settle().await;
    assert!(ticks(&w.state()).is_empty(), "{:?}", ticks(&w.state()));
    assert_eq!(all_told(&w.log()), 0, "nothing is told");
    w.finish().await;
}
