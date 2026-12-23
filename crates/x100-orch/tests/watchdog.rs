mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;

use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::Actor;
use x100_core::run::RunPurpose;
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
  { call = { delegate = { name = "Tech", task = { new = { title = "Queue up three features", ask = "Ship A, B and C.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { text = "On it." },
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
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low", priority = "{A}" } }, save = "a" },
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low", priority = "{B}" } }, save = "b" },
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature C", ask = "Build C.", attachments = [] } }, effort = "low", priority = "{C}" } }, save = "c3" },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Hire a tester." } } } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has the features.", done = 30 } } } },
]

# Two hours in, Tech makes Tester, with one slot, and gives it D and E.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Hire a tester." }
steps = [
  { call = { delegate = { name = "Tester", task = { new = { title = "Feature D", ask = "Test D.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Tester", task = { new = { title = "Feature E", ask = "Test E.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tester has D and E.", done = 40 } } } },
]
"#;

const REPORTS: &str = r#"
[[turn]]
when = { start_pack_contains = "PURPOSE: review\n" }
repeat = true
steps = [{ text = "No verdict yet." }]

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
when = { start_pack_contains = "NAME: Tester\n", input_contains = "A task for you: Feature " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Tester finished it." } } },
]

"#;

const ONE_AT_A_TIME: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Queue up" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Hire a tester." } } } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has A.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Feature A" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature B", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has B.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Feature B" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature C", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has C.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Feature C" }
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "A, B and C are in.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Hire a tester." }
steps = [
  { call = { delegate = { name = "Tester", task = { new = { title = "Feature D", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tester has D.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Feature D" }
steps = [
  { call = { delegate = { name = "Tester", task = { new = { title = "Feature E", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tester has E.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Feature E" }
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "D and E are in.", done = 50 } } } },
]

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

fn one_tick_by_the_first_retirement(w: &World) {
    let s = w.state();
    let settings = w.daemon.with_state(|d| d.settings().clone());
    let first = s
        .agents()
        .filter_map(|a| s.retires_at(a.id, settings.retire_after_age, settings.retire_after_tasks))
        .min()
        .expect("an agent is due to retire");
    let ticks = ticks(&s);
    assert!(
        ticks.len() == 1 && ticks[0] <= first,
        "one tick, due by the first retirement at {first:?}: {ticks:?}"
    );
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

async fn reported(priorities: [&str; 3]) -> (World, AgentId, [TaskId; 3]) {
    let script = script(priorities, REPORTS);
    let w = World::new(setup(&script)).await;
    let probe = std::env::var_os("ORCH_PROBE_MARKER").map(|marker| {
        let git = x100_store::Git::new(w.project_dir());
        let agent = AgentId::from_u128(0);
        let run = x100_core::id::RunId::from_u128(0);
        git.create_run_worktree(agent, run, "probe-retired", "main").unwrap();
        std::thread::spawn(move || {
            let marker = std::path::Path::new(&marker);
            let started = std::time::Instant::now();
            while !marker.exists() {
                assert!(started.elapsed() < Duration::from_secs(10), "Git did not reach the probe");
                std::thread::sleep(Duration::from_millis(1));
            }
            eprintln!("probe: removing the sibling after git opened its commondir");
            git.remove_run_worktree(agent, run).unwrap();
        })
    });
    w.send("Queue up three features").await;
    w.until("the three Coders reported", |s| {
        ["Feature A", "Feature B", "Feature C"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::InReview(..)))
        })
    })
    .await;
    w.settle().await;
    if let Some(probe) = probe {
        probe.join().unwrap();
    }
    let s = w.state();
    let abc = ["Feature A", "Feature B", "Feature C"].map(|t| task_titled(&s, t));
    for task in abc {
        assert_eq!(
            review_runs(&s, task),
            [(false, true), (true, false)],
            "{task}: the silent Review run was nudged, closed and retired, and a fresh one has the report"
        );
    }
    (w, agent(&s, "Tech"), abc)
}

fn review_runs(s: &ProjectState, task: TaskId) -> Vec<(bool, bool)> {
    let mut runs: Vec<_> = s
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Review && r.run.task == Some(task))
        .collect();
    runs.sort_by_key(|r| r.opened_at);
    runs.iter()
        .map(|r| {
            let retired = s
                .agent(r.run.agent)
                .is_some_and(|a| a.state == x100_core::agent::AgentState::Retired);
            (r.is_open(), retired)
        })
        .collect()
}

fn review(task: TaskId, failed: bool, since: Timestamp) -> StuckWork {
    StuckWork::Review {
        task,
        failed,
        since,
    }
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
async fn reports_left_in_review_are_told_most_urgent_first() {
    let (w, tech, [a, b, c]) = reported(["later", "urgent", "normal"]).await;
    assert!(told(&w.log(), tech).is_empty());
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    assert_eq!(
        told(&w.log(), tech),
        [InboxItem::Stuck {
            at: START + HOUR,
            work: vec![
                review(b, false, START),
                review(c, true, START),
                review(a, false, START)
            ]
        }]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unchanged_set_is_not_told_again_within_the_window() {
    let (w, tech, _) = reported(["normal", "normal", "normal"]).await;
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
    let (w, tech, [a, b, c]) = reported(["normal", "normal", "urgent"]).await;
    w.clock_to(START + HOUR).await;
    until_told(&w, tech, 1).await;
    let hired = START + 2 * HOUR;
    w.clock_to(hired).await;
    w.until("both Testers reported", |s| {
        ["Feature D", "Feature E"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::InReview(..)))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (d, e) = (task_titled(&s, "Feature D"), task_titled(&s, "Feature E"));
    assert_eq!(told(&w.log(), tech).len(), 1);
    w.clock_to(hired + HOUR).await;
    until_told(&w, tech, 2).await;
    assert_eq!(
        told(&w.log(), tech)[1],
        InboxItem::Stuck {
            at: hired + HOUR,
            work: vec![
                review(c, true, START),
                review(a, false, START),
                review(b, false, START),
                review(d, false, hired),
                review(e, false, hired),
            ]
        },
        "urgent C first, then by age"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_tells_nobody_again() {
    let (mut w, tech, _) = reported(["normal", "normal", "urgent"]).await;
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
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_project_schedules_no_tick() {
    let (w, tech, _) = reported(["normal", "normal", "normal"]).await;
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
    let script = format!("{HEAD}{ONE_AT_A_TIME}");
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
    one_tick_by_the_first_retirement(&w);
    w.clock_to(START + 24 * HOUR).await;
    w.until("Tech accepted D and E", |s| {
        ["Feature D", "Feature E"].iter().all(|t| {
            s.tasks()
                .any(|x| x.task.title == *t && matches!(x.state, TaskState::Done(..)))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let coders: Vec<_> = s.agents().filter(|a| a.name == "Coder").collect();
    assert_eq!(coders.len(), 3);
    assert!(
        coders
            .iter()
            .all(|a| a.state == x100_core::agent::AgentState::Retired),
        "each Coder retired a day after its work was done"
    );
    one_tick_by_the_first_retirement(&w);
    assert_eq!(all_told(&w.log()), 0, "nothing is told");
    w.finish().await;
}
