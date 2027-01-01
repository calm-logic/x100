mod common;
#[path = "handoff/rig.rs"]
mod rig;

use std::time::Duration;

use rig::*;
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::event::ProjectEvent;
use x100_core::fold::{ProjectState, Stuck, WaitingKind};
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::party::Party;
use x100_core::run::{Failure, HandoffCause, LeaseStart, LeaseState, TakeoverCause};
use x100_core::stuck::StuckKey;
use x100_core::task::{Report, TaskState};

fn reported(p: &ProjectState, task: TaskId) -> Option<Report> {
    match &p.task(task)?.state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => Some(r.clone()),
        _ => None,
    }
}

fn worker(p: &ProjectState, role: &str) -> Option<(AgentId, TaskId)> {
    let agent = p.agents().find(|a| a.name == role)?.id;
    let task = p
        .tasks()
        .find(|t| t.state.assignment().is_some_and(|a| a.assignee == agent))?
        .task
        .id;
    Some((agent, task))
}

const THREE: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO THREE" }
steps = [
  { call = { delegate = { name = "Crasher", task = { new = { title = "Crash", ask = "Crash every time.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on the crasher.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Crash" }
repeat = true
steps = [{ text = "about to crash" }, { crash = 4 }]

[[turn]]
when = { input_contains = "Reviewed: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The crasher's report is in.", coverage = [{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }] } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_failures_in_a_row_hold_the_agent_with_its_task_and_list_it() {
    let turns = format!("{}{THREE}", set_up("THREE"));
    let rig = Rig::start("three", &turns).await;
    rig.brief("THREE").await;
    let lead = rig.lead;
    let (crasher, task) = rig
        .until("the crasher has its task", |p| worker(p, "Crasher"))
        .await;
    let retry_at = rig
        .until("the crasher is held", |p| {
            p.jobs().find_map(|j| match (&j.job.does, j.state) {
                (
                    ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }),
                    JobState::Scheduled { due, .. },
                ) if *agent == crasher => Some(due),
                _ => None,
            })
        })
        .await;

    let leases = rig.leases_of(crasher);
    let providers: Vec<String> = leases.iter().map(|d| rig.provider(d.lease)).collect();
    assert_eq!(providers, [CHEAP, DEAR, CHEAP]);
    for pair in leases.windows(2) {
        let LeaseStart::Handoff(h) = &pair[1].grant.why else {
            panic!("a takeover: {:?}", pair[1].grant.why)
        };
        assert_eq!(h.replaces, pair[0].lease);
        assert!(matches!(
            h.cause,
            HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited { .. }))
        ));
    }

    let s = rig.state();
    assert!(
        reported(&s, task).is_none(),
        "{:?}",
        s.task(task).unwrap().state
    );
    assert!(
        matches!(&s.task(task).unwrap().state, TaskState::Pending(a) | TaskState::InProgress(a)
        if a.assignee == crasher && a.delegator == Party::Agent(lead))
    );
    let log = rig.log().await;
    assert!(!log.iter().any(|e| matches!(&e.event,
        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::Report { .. } | InboxItem::CouldNotStart { .. }, .. } }
            if *agent == lead)));
    let listed: Vec<_> = s
        .waiting()
        .into_iter()
        .filter(|i| i.agent() == Some(crasher))
        .map(|i| i.kind)
        .collect();
    assert_eq!(
        listed,
        vec![WaitingKind::Stuck {
            agent: crasher,
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task: Some(task),
                last: Failure::ProcessExited { code: Some(4) },
                retry_at: Some(retry_at),
            },
        }]
    );
    assert_eq!(rig.leases_of(crasher).len(), 3);
    assert!(
        rig.state()
            .leases()
            .all(|d| d.run.agent != crasher || !d.state.is_live())
    );
    rig.finish().await;
}

const RESTART: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO RESTART" }
steps = [
  { call = { delegate = { name = "Parts", task = { new = { title = "Both parts", ask = "Parts A and B.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Both parts are with Parts.", coverage = [{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }] } } },
]

[[turn]]
when = { input_contains = "A task for you: Both parts" }
steps = [
  { call = { delegate = { name = "Part A", task = { new = { title = "Part A", ask = "Build part A.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Part B", task = { new = { title = "Part B", ask = "Build part B.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Both parts are delegated." } } },
]

[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Part A" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A, after the restart." } } },
]

[[turn]]
when = { input_contains = "A task for you: Part A" }
steps = [
  { write = "a.txt", content = "part A, before the restart" },
  { run = "sleep 600" },
]

[[turn]]
when = { input_contains = "A task for you: Part B" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part B." } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killing_the_daemon_mid_task_every_working_agent_carries_on_after_the_restart() {
    let turns = format!("{}{RESTART}", set_up("RESTART"));
    let mut rig = Rig::start("restart", &turns).await;
    common::review_every_part(&rig.client, rig.project).await;
    rig.brief("RESTART").await;
    let (a, a_task) = rig
        .until("part A is delegated", |p| worker(p, "Part A"))
        .await;
    let (b, b_task) = rig
        .until("part B is delegated", |p| worker(p, "Part B"))
        .await;
    let first = rig.begins(a, "run").await;
    let before = rig.state();
    assert_eq!(before.agent(a).unwrap().state, AgentState::Working);
    assert_eq!(
        before.agent(b).unwrap().state,
        AgentState::Working,
        "B waits its turn, working"
    );
    let pids: Vec<u32> = rig
        .env
        .recorded_pids()
        .into_iter()
        .map(|(_, p)| p)
        .collect();

    rig.kill_and_restart_daemon().await;
    common::gone(&pids).await;

    let a_report = rig
        .until("part A is reported", |p| reported(p, a_task))
        .await;
    let b_report = rig
        .until("part B is reported", |p| reported(p, b_task))
        .await;
    assert_eq!(a_report.summary, "Part A, after the restart.");
    assert_eq!(b_report.summary, "Part B.");

    let leases = rig.leases_since(a, first);
    assert_eq!(leases.len(), 2, "{leases:#?}");
    assert_eq!(
        leases[0].state,
        LeaseState::Failed(Failure::DaemonRestarted)
    );
    let LeaseStart::Handoff(h) = &leases[1].grant.why else {
        panic!("A's work is taken over: {:?}", leases[1].grant.why)
    };
    assert_eq!(h.replaces, first);
    assert_eq!(
        h.cause,
        HandoffCause::Takeover(TakeoverCause::Failed(Failure::DaemonRestarted))
    );
    assert_eq!(
        std::fs::read_to_string(rig.worktree(a).join("a.txt")).unwrap(),
        "part A, before the restart"
    );
    let pack = rig.start_pack(leases[1].lease).await;
    assert!(
        pack.contains("the daemon restarted while it was working"),
        "{pack}"
    );
    rig.finish().await;
}

const PAUSE: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO PAUSE" }
steps = [
  { call = { delegate = { name = "Part A", task = { new = { title = "Part A", ask = "Build part A.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A is out.", coverage = [{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }] } } },
]

[[turn]]
when = { input_contains = "A task for you: Part A" }
steps = [
  { run = "until [ -e go-1 ]; do sleep 0.05; done" },
  { run = "until [ -e go-2 ]; do sleep 0.05; done" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A." } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_with_long_pauses_keeps_the_long_cache_after_a_restart() {
    let turns = format!("{}{PAUSE}", set_up("PAUSE"));
    let mut rig = Rig::start("pause", &turns).await;
    rig.brief("PAUSE").await;
    let (a, task) = rig
        .until("part A is delegated", |p| worker(p, "Part A"))
        .await;
    for n in 1..=2 {
        let gate = format!("go-{n}");
        rig.calls(a, &gate).await;
        assert!(!rig.state().long_cache(a));
        rig.clock_to(START + Duration::from_secs(n * 6 * 60)).await;
        std::fs::write(rig.worktree(a).join(&gate), "").unwrap();
    }
    rig.until("part A is reported", |p| reported(p, task)).await;
    assert!(rig.state().long_cache(a));

    rig.kill_and_restart_daemon().await;
    assert!(rig.state().long_cache(a));
    rig.finish().await;
}

const POLISH: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO POLISH" }
steps = [
  { call = { delegate = { name = "Part A", task = { new = { title = "Part A", ask = "Build part A.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Part A is out.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Part A" }
steps = [
  { write = "a.txt", content = "part A" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A." } } },
]

[[turn]]
when = { input_contains = "Landed: " }
steps = [
  { run = "until [ -e go ]; do sleep 0.05; done" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "It is built.", coverage = [{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }] } } },
]
"#;

fn told_to_report(p: &ProjectState, lead: AgentId) -> Option<()> {
    let told = p.stuck_told(lead)?;
    let unreported = |k: &StuckKey| matches!(k, StuckKey::Unreported(_));
    told.keys.iter().any(unreported).then_some(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_told_that_every_part_is_in_is_not_told_again_after_a_restart() {
    let turns = format!("{}{POLISH}", set_up("POLISH"));
    let mut rig = Rig::start("polish", &turns).await;
    let whole = rig.brief("POLISH").await;
    rig.calls(rig.lead, "until [").await;
    rig.clock_to(START + Duration::from_secs(4 * 60)).await;
    let lead = rig.lead;
    rig.until("the lead is told", |p| told_to_report(p, lead))
        .await;
    std::fs::write(rig.worktree(lead).join("go"), "").unwrap();
    rig.until("the whole is reported", |p| reported(p, whole))
        .await;
    let before = rig.state().stuck_told(lead).cloned();
    rig.kill_and_restart_daemon().await;
    assert_eq!(rig.state().stuck_told(lead).cloned(), before);
    rig.finish().await;
}

const LAST: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO LAST" }
steps = [
  { call = { delegate = { name = "Part A", task = { new = { title = "Part A", ask = "Build part A.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Part B", task = { new = { title = "Part B", ask = "Build part B.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Both parts are out.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Part A" }
steps = [
  { write = "a.txt", content = "part A" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A." } } },
]

[[turn]]
when = { input_contains = "A task for you: Part B" }
steps = [
  { run = "until [ -e go ]; do sleep 0.05; done" },
  { write = "b.txt", content = "part B" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part B." } } },
]

[[turn]]
when = { input_contains = "Landed: " }
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting.", done = 50 } } } }]
"#;

fn told_it_is_last(p: &ProjectState, holder: AgentId) -> Option<()> {
    let told = p.stuck_told(holder)?;
    let last = |k: &StuckKey| matches!(k, StuckKey::LastPart(_));
    told.keys.iter().any(last).then_some(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_part_told_that_the_others_are_in_is_not_told_again_after_a_restart() {
    let turns = format!("{}{LAST}", set_up("LAST"));
    let mut rig = Rig::start("last", &turns).await;
    rig.brief("LAST").await;
    let (_, a_task) = rig
        .until("part A is delegated", |p| worker(p, "Part A"))
        .await;
    let (b, b_task) = rig
        .until("part B is delegated", |p| worker(p, "Part B"))
        .await;
    rig.calls(b, "until [").await;
    rig.until("only part B is out", |p| {
        p.task(a_task)?.done_at?;
        p.last_part_since(b_task)
    })
    .await;
    rig.clock_to(START + Duration::from_secs(8 * 60)).await;
    rig.until("part B is told", |p| told_it_is_last(p, b)).await;
    let before = rig.state().stuck_told(b).cloned();

    rig.kill_and_restart_daemon().await;
    assert_eq!(rig.state().stuck_told(b).cloned(), before);
    std::fs::write(rig.worktree(b).join("go"), "").unwrap();
    rig.until("part B is reported", |p| reported(p, b_task))
        .await;
    assert_eq!(rig.state().stuck_told(b).cloned(), before);
    rig.finish().await;
}
