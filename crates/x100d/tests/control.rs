mod common;
#[path = "handoff/rig.rs"]
mod rig;

use std::process::Command;
use std::time::{Duration, Instant};

use common::WAIT;
use rig::*;
use x100_core::action::AskMeAbout;
use x100_core::comment::Target;
use x100_core::control::StopTarget;
use x100_core::event::ProjectEvent;
use x100_core::fold::{Key, ProjectState};
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, JobState, ProjectJob, ProjectRoutine};
use x100_core::project::SettingChange;
use x100_core::run::{
    EndReason, Failure, HandoffCause, LeaseEvent, LeaseStart, LeaseState, StopReason, TakeoverCause,
};
use x100_core::task::TaskState;
use x100_core::time::Timestamp;
use x100_proto::{
    ChangeProjectSetting, PauseProject, PostComment, ResumeProject, StartWorkAgain, StopWork,
};

fn holder(p: &ProjectState, title: &str) -> Option<(AgentId, TaskId)> {
    let t = p.tasks().find(|t| t.task.title == title)?;
    Some((t.state.assignment()?.assignee, t.task.id))
}

fn reported_summary(p: &ProjectState, task: TaskId) -> Option<String> {
    match &p.task(task)?.state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => Some(r.summary.clone()),
        _ => None,
    }
}

const STOP: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO STOP" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Site", charter = "Runs the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Site}}" }, task = { new = { title = "Site work", ask = "Both parts.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on Site.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Site work" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Part B", charter = "Builds part B." } }, task = { new = { title = "Part B", ask = "Build part B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { delegate = { to = { new_worker = { role = "Part A", charter = "Builds part A." } }, task = { new = { title = "Part A", ask = "Build part A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on part A.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Part B" }
steps = [
  { call = { schedule = { when = { once = { at = 1795000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting for later.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Part A" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part A, after the stop." } } },
]

[[turn]]
when = { input_contains = "A task for you: Part A" }
steps = [
  { write = "a.txt", content = "part A, not committed" },
  { run = "trap '' TERM; echo $$ > shell.pid; echo started > started.txt; while true; do sleep 1; done" },
]

[[turn]]
when = { input_contains = "The builder stopped a task you delegated" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Site work is stopped.", done = 10 } } } },
]
"#;

struct Stopped {
    team_lead: AgentId,
    site: TaskId,
    a: AgentId,
    a_task: TaskId,
    b: AgentId,
    b_task: TaskId,
}

async fn until_a_is_mid_turn(rig: &Rig) -> Stopped {
    rig.brief("STOP").await;
    let (team_lead, site) = rig
        .until("the lead has its task", |p| holder(p, "Site work"))
        .await;
    let (b, b_task) = rig.until("B has its task", |p| holder(p, "Part B")).await;
    let (a, a_task) = rig.until("A has its task", |p| holder(p, "Part A")).await;
    rig.begins(a, "run").await;
    let started = rig.worktree(a).join("started.txt");
    let until = Instant::now() + WAIT;
    while !started.exists() {
        assert!(Instant::now() < until, "A's command never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for agent in [team_lead, a, b] {
        rig.until("each of the three has a live connection", |p| {
            p.acting_lease(agent).map(|_| ())
        })
        .await;
    }
    Stopped {
        team_lead,
        site,
        a,
        a_task,
        b,
        b_task,
    }
}

fn last_lease_state(p: &ProjectState, agent: AgentId) -> Option<LeaseState> {
    let d = *p.agent(agent)?.leases.last()?;
    Some(p.lease(d)?.state.clone())
}

fn head(rig: &Rig, agent: AgentId) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(rig.worktree(agent))
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn checkpointed(rig: &Rig, agent: AgentId, file: &str) -> String {
    let name = match rig.leases_of(agent).last().and_then(|d| d.run.task) {
        Some(t) => format!("{agent}-{t}"),
        None => agent.to_string(),
    };
    let out = Command::new("git")
        .arg("-C")
        .arg(&rig.dir)
        .arg("show")
        .arg(format!("refs/x100/checkpoints/{name}:{file}"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_task_ends_its_connections_keeps_its_work_and_tells_its_delegator() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let turns = format!("{}{STOP}", set_up("STOP"));
    let rig = Rig::start("stop", &turns).await;
    let s = until_a_is_mid_turn(&rig).await;
    let a_lease = rig.state().acting_lease(s.a).unwrap();
    let a_pids: Vec<u32> = rig
        .env
        .recorded_pids()
        .into_iter()
        .filter(|(owner, _)| *owner == a_lease.to_string())
        .map(|(_, p)| p)
        .collect();
    assert!(!a_pids.is_empty());
    let a_head = head(&rig, s.a);

    let asked = Instant::now();
    rig.client
        .request(StopWork {
            project: rig.project,
            target: StopTarget::Task(s.site),
        })
        .await
        .expect("the stop is taken");
    assert!(
        asked.elapsed() < WAIT,
        "the stop returns though A ignores SIGTERM"
    );

    let p = rig.state();
    for agent in [s.team_lead, s.a, s.b] {
        assert_eq!(
            last_lease_state(&p, agent),
            Some(LeaseState::Ended(EndReason::Stopped(
                StopReason::StoppedByBuilder
            ))),
            "{agent}"
        );
        assert!(p.acting_lease(agent).is_none());
        assert!(p.stop_holding(agent).is_some());
    }
    common::gone(&a_pids).await;
    assert!(p.stop_holding(rig.lead).is_none());

    for (task, agent) in [(s.site, s.team_lead), (s.a_task, s.a), (s.b_task, s.b)] {
        assert!(p.stop_covering(task).is_some());
        assert_eq!(
            p.task(task).unwrap().state.assignment().unwrap().assignee,
            agent
        );
    }
    assert!(
        p.waiting()
            .iter()
            .any(|w| w.key() == Key::Stopped(StopTarget::Task(s.site)))
    );

    assert_eq!(
        std::fs::read_to_string(rig.worktree(s.a).join("a.txt")).unwrap(),
        "part A, not committed"
    );
    assert_eq!(checkpointed(&rig, s.a, "a.txt"), "part A, not committed");
    assert_eq!(head(&rig, s.a), a_head, "the stop committed to A's branch");

    let log = rig.log().await;
    assert!(log.iter().any(|e| matches!(&e.event,
        ProjectEvent::Agent { agent, event: x100_core::agent::AgentEvent::Delivered { what: InboxItem::Stopped { task }, .. } }
            if *agent == rig.lead && *task == s.site)));
    let lead = rig.lead;
    rig.until("the project lead handles the stop", |p| {
        let told = p
            .agent(lead)?
            .items
            .values()
            .any(|i| matches!(i, InboxItem::Stopped { .. }));
        (!told && p.agent(lead)?.inbox.is_empty()).then_some(())
    })
    .await;

    let leases_before = rig.leases_of(s.a).len();
    rig.client
        .request(PostComment {
            project: rig.project,
            on: Target::Task(s.a_task),
            body: "Keep the copy short.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap();
    rig.until("A has the comment", |p| {
        p.agent(s.a)?
            .items
            .values()
            .any(|i| matches!(i, InboxItem::Comment { .. }))
            .then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.leases_of(s.a).len(), leases_before);

    rig.client
        .request(StartWorkAgain {
            project: rig.project,
            target: StopTarget::Task(s.site),
        })
        .await
        .unwrap();
    let summary = rig
        .until("A reports after the stop", |p| {
            reported_summary(p, s.a_task)
        })
        .await;
    assert_eq!(summary, "Part A, after the stop.");
    let after = rig.leases_of(s.a);
    let LeaseStart::Handoff(h) = &after.last().unwrap().grant.why else {
        panic!(
            "A's work is taken over: {:?}",
            after.last().unwrap().grant.why
        )
    };
    assert_eq!(h.replaces, a_lease);
    assert_eq!(
        h.cause,
        HandoffCause::Takeover(TakeoverCause::Stopped(StopReason::StoppedByBuilder))
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_a_connection_whose_command_ignores_sigterm() {
    let turns = format!("{}{STOP}", set_up("STOP"));
    let rig = Rig::start("stubborn", &turns).await;
    rig.client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .unwrap();
    let s = until_a_is_mid_turn(&rig).await;
    let pid: u32 = std::fs::read_to_string(rig.worktree(s.a).join("shell.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(common::running(pid));
    let asked = Instant::now();
    rig.client
        .request(StopWork {
            project: rig.project,
            target: StopTarget::Task(s.site),
        })
        .await
        .expect("the stop is taken");
    let took = asked.elapsed();
    assert!(
        !common::running(pid),
        "the command that ignored SIGTERM is gone"
    );
    assert!(took < Duration::from_secs(10), "the stop took {took:?}");
    assert_eq!(
        last_lease_state(&rig.state(), s.a),
        Some(LeaseState::Ended(EndReason::Stopped(
            StopReason::StoppedByBuilder
        )))
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_holds_across_a_daemon_killed_before_its_connections_ended() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let turns = format!("{}{STOP}", set_up("STOP"));
    let mut rig = Rig::start("stopkill", &turns).await;
    let s = until_a_is_mid_turn(&rig).await;
    let a_lease = rig.state().acting_lease(s.a).unwrap();
    let pids: Vec<u32> = rig
        .env
        .recorded_pids()
        .into_iter()
        .map(|(_, p)| p)
        .collect();

    let client = rig.client.clone();
    let project = rig.project;
    let site = s.site;
    let asked = tokio::spawn(async move {
        let _ = client
            .request(StopWork {
                project,
                target: StopTarget::Task(site),
            })
            .await;
    });
    rig.until("the stop is recorded", |p| p.stop_holding(s.a).map(|_| ()))
        .await;
    assert!(
        rig.state().lease(a_lease).unwrap().state.is_live(),
        "A's connection has not ended yet"
    );
    rig.kill_and_restart_daemon().await;
    asked.abort();
    common::gone(&pids).await;

    let p = rig.state();
    for agent in [s.team_lead, s.a, s.b] {
        assert!(
            p.stop_holding(agent).is_some(),
            "the stop survives the restart"
        );
        assert!(p.acting_lease(agent).is_none());
    }
    assert_eq!(
        p.lease(a_lease).unwrap().state,
        LeaseState::Failed(Failure::DaemonRestarted)
    );
    let a_leases = rig.leases_of(s.a).len();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        rig.leases_of(s.a).len(),
        a_leases,
        "no connection starts for stopped work"
    );
    assert_eq!(
        std::fs::read_to_string(rig.worktree(s.a).join("a.txt")).unwrap(),
        "part A, not committed"
    );

    rig.client
        .request(StartWorkAgain {
            project: rig.project,
            target: StopTarget::Task(s.site),
        })
        .await
        .unwrap();
    let summary = rig
        .until("A reports after the restart", |p| {
            reported_summary(p, s.a_task)
        })
        .await;
    assert_eq!(summary, "Part A, after the stop.");
    rig.finish().await;
}

const PAUSE: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO PAUSE" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Timers", charter = "Keeps time.", effort = { min = "low", max = "high" }, budget = 2000000 }, { role = "Checker", charter = "Checks.", effort = { min = "low", max = "high" }, budget = 2000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Timers}}" }, task = { new = { title = "Timed work", ask = "Wake in an hour.", attachments = [] } }, effort = "low" } }, save = "timed" },
  { call = { schedule = { when = { every = { first = 1794007200000, every = { secs = 7200, nanos = 0 } } }, does = { delegate = { to = "{{team.Checker}}", title = "Check", ask = "Check.", effort = "low" } } } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on Timers.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Timed work" }
steps = [
  { call = { schedule = { when = { once = { at = 1794003600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "WAKE-NOTE" } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting an hour.", done = 5 } } } },
]

[[turn]]
when = { input_contains = "WAKE-NOTE" }
repeat = true
steps = [
  { text = "woke on WAKE-NOTE" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Timed work done." } } },
]

[[turn]]
when = { input_contains = "A task for you: Check" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Checked." } } },
]

[[turn]]
when = { input_contains = "WHILE PAUSED" }
repeat = true
steps = [
  { call = { post = { to = "lead", text = "Heard you, after the pause.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Answered.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]
"#;

fn turns_started_after(log: &[x100_core::event::Envelope<ProjectEvent>], seq: u64) -> usize {
    log.iter()
        .filter(|e| e.seq.0 > seq)
        .filter(|e| {
            matches!(
                e.event,
                ProjectEvent::Lease {
                    event: LeaseEvent::TurnStarted { .. },
                    ..
                } | ProjectEvent::Run {
                    event: x100_core::run::RunEvent::LeaseGranted { .. },
                    ..
                }
            )
        })
        .count()
}

fn fired(log: &[x100_core::event::Envelope<ProjectEvent>], job: x100_core::id::JobId) -> usize {
    log.iter()
        .filter(|e| {
            matches!(e.event, ProjectEvent::Job { job: j, event: JobEvent::Fired { .. } } if j == job)
        })
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_project_starts_no_turn_holds_its_timers_and_resumes_where_it_was() {
    let turns = format!("{}{PAUSE}", set_up("PAUSE"));
    let mut rig = Rig::start("pause", &turns).await;
    rig.client
        .request(ChangeProjectSetting {
            project: rig.project,
            change: SettingChange::AskMeAbout(AskMeAbout::Nothing),
        })
        .await
        .unwrap();
    rig.brief("PAUSE").await;
    let (team_lead, timed) = rig
        .until("Timers has its task", |p| holder(p, "Timed work"))
        .await;
    let lead = rig.lead;
    rig.until("the project lead and the lead wait", |p| {
        let waiting = |a: AgentId| p.agent(a).is_some_and(|r| !r.waits.is_empty());
        let running = p.leases().any(|d| d.state == LeaseState::Running);
        (waiting(lead) && waiting(team_lead) && !running).then_some(())
    })
    .await;
    let p = rig.state();
    let job_of = |f: &dyn Fn(&ProjectJob) -> bool| {
        p.jobs()
            .find(|j| matches!(j.state, JobState::Scheduled { .. }) && f(&j.job.does))
            .map(|j| j.job.id)
            .unwrap()
    };
    let wake = job_of(&|d| matches!(d, ProjectJob::Wake { note, .. } if note == "WAKE-NOTE"));
    let check = job_of(&|d| matches!(d, ProjectJob::Delegate { title, .. } if title == "Check"));
    let deadlines: Vec<(x100_core::id::JobId, Timestamp)> = p
        .jobs()
        .filter_map(|j| match (&j.job.does, j.state) {
            (
                ProjectJob::Routine(ProjectRoutine::WaitDeadline { .. }),
                JobState::Scheduled { due, .. },
            ) => Some((j.job.id, due)),
            _ => None,
        })
        .collect();
    assert_eq!(deadlines.len(), 2, "the project lead's wait and the lead's");

    rig.client
        .request(PauseProject {
            project: rig.project,
        })
        .await
        .unwrap();
    let paused_at = rig.state().seq().unwrap().0;
    rig.client
        .send_chat(rig.project, "WHILE PAUSED", vec![], None)
        .await
        .unwrap();

    let ten_hours = START + Duration::from_secs(10 * 3600);
    rig.clock_to(ten_hours).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = rig.log().await;
    assert_eq!(
        turns_started_after(&log, paused_at),
        0,
        "no turn in a pause"
    );
    assert_eq!(fired(&log, wake), 0);
    assert_eq!(fired(&log, check), 0);
    assert!(!log.iter().any(|e| e.seq.0 > paused_at
        && matches!(
            &e.event,
            ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::WaitEnded {
                    end: x100_core::wait::WaitEnd::Expired,
                    ..
                },
                ..
            }
        )));

    rig.kill_and_restart_daemon().await;
    assert!(rig.state().is_paused());
    rig.clock_to(ten_hours + Duration::from_secs(3600)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = rig.log().await;
    assert_eq!(
        turns_started_after(&log, paused_at),
        0,
        "no turn after a restart either"
    );
    assert_eq!(fired(&log, wake), 0);

    rig.client
        .request(ResumeProject {
            project: rig.project,
        })
        .await
        .unwrap();
    let resumed = rig.state();
    let mut moved = 0;
    for (job, due) in &deadlines {
        match resumed.job(*job).unwrap().state {
            JobState::Scheduled { due: now_due, .. } => {
                assert!(now_due > *due + Duration::from_secs(10 * 3600), "{job}");
                moved += 1;
            }
            JobState::Cancelled => {}
            other => panic!("{job} is {other:?}"),
        }
    }
    assert_eq!(moved, 1, "the lead's deadline is still to come, later");
    rig.clock_to(ten_hours + Duration::from_secs(3600) + Duration::from_millis(1))
        .await;
    rig.until("the lead woke and reported", |p| reported_summary(p, timed))
        .await;
    rig.until("a check was delegated and reported", |p| {
        let checks: Vec<_> = p.tasks().filter(|t| t.task.title == "Check").collect();
        (checks.len() == 1 && reported_summary(p, checks[0].task.id).is_some()).then_some(())
    })
    .await;
    rig.until(
        "the project lead answered the message sent in the pause",
        |p| {
            p.messages()
                .find(|m| m.message.body == "Heard you, after the pause.")
                .map(|_| ())
        },
    )
    .await;
    let log = rig.log().await;
    assert_eq!(fired(&log, wake), 1, "the wake fires once");
    assert_eq!(
        fired(&log, check),
        1,
        "the repeating check fires once for all it missed"
    );
    let woke = rig
        .transcript(team_lead)
        .await
        .iter()
        .filter(|e| matches!(&e.body, x100_core::thread::ItemBody::Text { text } if text == "woke on WAKE-NOTE"))
        .count();
    assert_eq!(woke, 1);
    let p = rig.state();
    assert_eq!(
        p.task(timed).unwrap().state.assignment().unwrap().assignee,
        team_lead
    );
    assert!(!p.is_paused());
    rig.finish().await;
}
