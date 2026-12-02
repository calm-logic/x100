//! The project's after-merge command, in-process on the fake clock with real git and a real
//! `/bin/sh`: a merge into main runs it once on the new main after main is quiet, merges close
//! together or during a run are covered by one run of the newest, a merge into a lead's branch
//! runs nothing, a run that does not pass waits for the builder until one passes, a run past its
//! limit is stopped with what it started, and what it prints is cut of credential values. Only
//! the builder sets it.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use x100_core::after_merge::{AfterMerge, AfterMergeOutcome, AfterMergeStart};
use x100_core::event::ProjectEvent;
use x100_core::fold::{ProjectState, WaitingKind};
use x100_core::git::CommitId;
use x100_core::id::CredentialRef;
use x100_core::job::{ProjectJob, ProjectRoutine};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::TaskState;
use x100_core::time::Clock;

const QUIET: Duration = Duration::from_secs(5 * 60);
const MINUTE: Duration = Duration::from_secs(60);

const HEAD: &str = r#"
[harness]
name = "fake-after-merge"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
"#;

/// The chief hands each of the builder's tasks to a worker of its own, which writes a file of its
/// own, and accepts and reports it, so each lands on main as a merge of its own.
const CHIEF: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Change " }
repeat = true
steps = [
  { call = { delegate = { to = { new_worker = { role = "Coder {{input:Current task}}", charter = "Writes one change." } }, task = { new = { title = "Write it", ask = "One file.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "With a coder.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write it" }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "work\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Written." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done.", no_evidence = "This test has no browser." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

/// The chief hands the work to a lead, whose worker's work merges into the lead's branch; the lead
/// accepts it and never reports, so nothing reaches main.
const LEAD: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Current task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Site", charter = "Writes the site." } }, task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Current task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the site" }
steps = [
  { write = "site.html", content = "<p>Fernleaf</p>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Site written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { text = "Holding it here." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

async fn world(turns: &str) -> World {
    world_with(turns, x100_vault::Redactor::for_values(&[])).await
}

async fn world_with(turns: &str, redactor: x100_vault::Redactor) -> World {
    let script = format!("{HEAD}{turns}");
    let mut setup = Setup::new(&script);
    setup.redactor = redactor;
    World::new(setup).await
}

/// `path` quoted for the shell.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

/// A command on the host, after main has been quiet for [`QUIET`].
fn on_host(command: String) -> AfterMerge {
    AfterMerge {
        on_host: true,
        quiet_for: QUIET,
        ..AfterMerge::new(command)
    }
}

fn set(w: &World, a: Option<AfterMerge>) {
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::AfterMerge(a)),
        )
        .expect("the builder's setting is taken");
}

/// A command that writes the commit it runs for as a line of `ran`, and then waits for `go` to
/// exist when it is given.
fn recording(ran: &Path, go: Option<&Path>) -> String {
    let wait = go.map_or_else(String::new, |go| {
        format!("\nwhile [ ! -e {} ]; do sleep 0.05; done", quoted(go))
    });
    format!("printf '%s\\n' \"$X100_COMMIT\" >> {}{wait}", quoted(ran))
}

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn starts(w: &World) -> Vec<AfterMergeStart> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::AfterMergeStarted(s) => Some(s),
            _ => None,
        })
        .collect()
}

fn ends(w: &World) -> Vec<(CommitId, AfterMergeOutcome, String)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::AfterMergeFinished {
                commit,
                outcome,
                output,
            } => Some((commit, outcome, output)),
            _ => None,
        })
        .collect()
}

fn looks_scheduled(w: &World) -> usize {
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::JobScheduled(j)
                if j.does == ProjectJob::Routine(ProjectRoutine::AfterMerge))
        })
        .count()
}

/// The looks scheduled, once there are `n` or after the usual wait: the project's loop schedules
/// one after it records the merge, so a count read at once can come before it.
async fn looks_scheduled_soon(w: &World, n: usize) -> usize {
    for _ in 0..500 {
        if looks_scheduled(w) >= n {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    looks_scheduled(w)
}

/// Sends the builder a task the chief does itself, and waits for its merge into main: the commit
/// main is at after it.
async fn merge(w: &World, n: u32) -> CommitId {
    let task = w.send(&format!("Change {n}")).await;
    w.until("the change is on main", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let merged = w
        .state()
        .project()
        .and_then(|p| p.after_merge.merged.clone())
        .expect("a merge into main is recorded")
        .0;
    let head = x100_store::Git::new(w.project_dir())
        .resolve("HEAD")
        .expect("main's head");
    assert_eq!(merged, head, "the merge recorded is main's tip");
    merged
}

fn running(s: &ProjectState) -> bool {
    s.project().is_some_and(|p| p.after_merge.running.is_some())
}

/// Waits until `n` runs have ended, by the log.
async fn ended(w: &World, n: usize) {
    let (_, mut events) = w.store.log.snapshot_and_follow();
    loop {
        if ends(w).len() >= n {
            return;
        }
        match tokio::time::timeout(WAIT, events.recv()).await {
            Ok(Some(_)) => {}
            _ => panic!("timed out waiting for {n} runs to end\n{}", w.summary()),
        }
    }
}

/// Waits, in real time, for a file the command writes.
async fn written(path: &Path) {
    let until = std::time::Instant::now() + WAIT;
    while !path.exists() {
        assert!(
            std::time::Instant::now() < until,
            "{} was never written",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn alive(pid: u32) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    !stat.is_empty() && !stat.starts_with('Z')
}

fn file(w: &World, name: &str) -> PathBuf {
    w.dir.path().join(name)
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_builder_sets_the_command_and_only_the_daemon_records_a_run() {
    let w = world(CHIEF).await;
    let ceo = w.ceo;
    let setting = ProjectEvent::SettingChanged(SettingChange::AfterMerge(Some(on_host(
        "make install".into(),
    ))));
    for by in [Actor::Agent(ceo), Actor::Daemon] {
        assert!(
            w.store.log.append(by, setting.clone()).is_err(),
            "the log refuses the command from {by:?}"
        );
    }
    let cleared = ProjectEvent::SettingChanged(SettingChange::AfterMerge(None));
    assert!(w.store.log.append(Actor::Agent(ceo), cleared).is_err());
    let start = ProjectEvent::AfterMergeStarted(AfterMergeStart {
        commit: CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()),
        command: "make install".into(),
        on_host: true,
        timeout: Duration::from_secs(60),
        by_hand: true,
    });
    for by in [Actor::Agent(ceo), Actor::Builder] {
        assert!(
            w.store.log.append(by, start.clone()).is_err(),
            "the log refuses a run started by {by:?}"
        );
    }
    assert!(w.state().project().unwrap().settings.after_merge.is_none());
    w.store
        .log
        .append(Actor::Builder, setting)
        .expect("the builder sets it");
    assert!(w.state().project().unwrap().settings.after_merge.is_some());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_into_main_runs_the_command_once_on_the_new_main() {
    let w = world(CHIEF).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    let commit = merge(&w, 1).await;

    // Nothing runs until main has been quiet for a while; a look is scheduled for then.
    assert!(starts(&w).is_empty());
    assert_eq!(looks_scheduled_soon(&w, 1).await, 1);
    let merged_at = w
        .state()
        .project()
        .unwrap()
        .after_merge
        .merged
        .clone()
        .unwrap()
        .1;
    w.clock_to(merged_at + QUIET - MINUTE).await;
    assert!(starts(&w).is_empty(), "main has not been quiet long enough");

    w.clock_to(merged_at + QUIET).await;
    ended(&w, 1).await;
    let started = starts(&w);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].commit, commit);
    assert!(started[0].on_host && !started[0].by_hand);
    assert_eq!(ends(&w)[0].1, AfterMergeOutcome::Passed);
    assert_eq!(
        lines(&ran),
        vec![commit.0.clone()],
        "X100_COMMIT is main's tip"
    );

    // Main is not run again for the same merge.
    w.clock_to(merged_at + 3 * QUIET).await;
    w.settle().await;
    assert_eq!(starts(&w).len(), 1);
    assert_eq!(lines(&ran).len(), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn merges_close_together_are_run_once_on_the_newest() {
    let w = world(CHIEF).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    let t = w.clock.now();
    let mut last = merge(&w, 1).await;
    for n in 2..=3 {
        w.clock_to(t + MINUTE * (n - 1)).await;
        last = merge(&w, n).await;
    }
    // Five minutes after the first merge main has been quiet for three only.
    w.clock_to(t + QUIET).await;
    w.settle().await;
    assert!(starts(&w).is_empty(), "{:?}", starts(&w));

    w.clock_to(t + MINUTE * 2 + QUIET).await;
    ended(&w, 1).await;
    let started = starts(&w);
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0].commit, last);
    assert_eq!(lines(&ran), vec![last.0.clone()]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn merges_during_a_run_are_run_once_after_it_on_the_newest() {
    let w = world(CHIEF).await;
    let (ran, go) = (file(&w, "ran"), file(&w, "go"));
    set(&w, Some(on_host(recording(&ran, Some(&go)))));
    let first = merge(&w, 1).await;
    let t = w.clock.now();
    w.clock_to(t + QUIET).await;
    w.until("the first run is under way", running).await;
    written(&ran).await;

    merge(&w, 2).await;
    let newest = merge(&w, 3).await;
    w.clock_to(t + QUIET * 3).await;
    assert_eq!(starts(&w).len(), 1, "one run at a time");

    std::fs::write(&go, "").unwrap();
    ended(&w, 1).await;
    // The merges that came in while it ran are owed one run, once main is quiet.
    w.clock_to(t + QUIET * 4).await;
    ended(&w, 2).await;
    let commits: Vec<CommitId> = starts(&w).into_iter().map(|s| s.commit).collect();
    assert_eq!(commits, vec![first.clone(), newest.clone()]);
    assert_eq!(lines(&ran), vec![first.0, newest.0]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workers_task_its_lead_accepts_lands_on_main_and_runs_the_command() {
    let w = world(LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    w.send("Ship it").await;
    w.until("the worker's work has landed on main", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;
    // Every accepted task lands on main, so the lead's accept is a merge the command follows.
    let site = w
        .state()
        .tasks()
        .find(|t| t.task.title == "Write the site")
        .and_then(|t| t.merged.clone())
        .expect("the worker's task landed");
    assert!(
        w.state().project().unwrap().after_merge.merged.is_some(),
        "the landing is a merge into main"
    );
    w.clock_to(w.clock.now() + QUIET * 12).await;
    w.settle().await;
    let commits: Vec<CommitId> = starts(&w).into_iter().map(|s| s.commit).collect();
    assert!(!commits.is_empty(), "the command ran after main was quiet");
    written(&ran).await;
    assert!(
        lines(&ran)
            .iter()
            .any(|l| *l == site.0 || commits.iter().any(|c| c.0 == *l)),
        "it ran on main with the landing in it"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_fails_waits_for_the_builder_until_one_passes() {
    let w = world(CHIEF).await;
    set(&w, Some(on_host("echo broken; exit 3".into())));
    let commit = merge(&w, 1).await;
    w.clock_to(w.clock.now() + QUIET).await;
    ended(&w, 1).await;
    let (_, outcome, output) = ends(&w).remove(0);
    assert_eq!(outcome, AfterMergeOutcome::Failed { exit: Some(3) });
    assert!(output.contains("broken"), "{output}");
    let waiting: Vec<WaitingKind> = w.state().waiting().into_iter().map(|i| i.kind).collect();
    assert!(
        waiting.contains(&WaitingKind::AfterMerge {
            commit: commit.clone(),
            outcome: outcome.clone(),
        }),
        "{waiting:?}"
    );

    // Mended, and run by hand: it passes, and the item leaves.
    set(&w, Some(on_host("true".into())));
    assert!(
        w.state()
            .waiting()
            .iter()
            .any(|i| matches!(i.kind, WaitingKind::AfterMerge { .. })),
        "a new command alone does not clear it"
    );
    let ran = w.orch.run_after_merge(w.project).await.expect("it runs");
    assert_eq!(ran, commit);
    ended(&w, 2).await;
    assert_eq!(ends(&w)[1].1, AfterMergeOutcome::Passed);
    assert!(starts(&w)[1].by_hand);
    assert!(
        !w.state()
            .waiting()
            .iter()
            .any(|i| matches!(i.kind, WaitingKind::AfterMerge { .. })),
        "{:?}",
        w.state().waiting()
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_past_its_limit_is_stopped_with_what_it_started() {
    let w = world(CHIEF).await;
    let child = file(&w, "child");
    let limit = Duration::from_secs(10 * 60);
    set(
        &w,
        Some(AfterMerge {
            timeout: limit,
            ..on_host(format!("sleep 600 & echo $! > {}\nwait", quoted(&child)))
        }),
    );
    w.orch.run_after_merge(w.project).await.expect("it runs");
    written(&child).await;
    let pid: u32 = lines(&child)[0].parse().unwrap();
    assert!(alive(pid));
    let started = w
        .state()
        .project()
        .unwrap()
        .after_merge
        .running
        .clone()
        .unwrap()
        .1;
    w.clock_to(started + limit - MINUTE).await;
    assert!(ends(&w).is_empty() && alive(pid), "it runs until its limit");

    w.clock_to(started + limit).await;
    ended(&w, 1).await;
    assert_eq!(ends(&w)[0].1, AfterMergeOutcome::TimedOut);
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while alive(pid) {
        assert!(
            std::time::Instant::now() < until,
            "what the command started is still running"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_run_prints_is_cut_of_credential_values() {
    let secret = x100_vault::SecretValue::from("tok_live_0123456789abcdef");
    let reference = CredentialRef::from_u128(7);
    let redactor = x100_vault::Redactor::for_values(&[(reference, &secret)]);
    let w = world_with(CHIEF, redactor).await;
    set(
        &w,
        Some(on_host(
            "echo before; echo \"key tok_live_0123456789abcdef here\" >&2; echo after".into(),
        )),
    );
    w.orch.run_after_merge(w.project).await.expect("it runs");
    ended(&w, 1).await;
    let (_, outcome, output) = ends(&w).remove(0);
    assert_eq!(outcome, AfterMergeOutcome::Passed);
    assert!(!output.contains("tok_live"), "{output}");
    assert!(output.contains(&reference.to_string()), "{output}");
    assert!(
        output.contains("before") && output.contains("after"),
        "{output}"
    );
    // The whole output, kept in the project's store, is cut the same way.
    let runs: Vec<_> = std::fs::read_dir(w.store.dir.join("after-merge"))
        .expect("the runs' directory")
        .flatten()
        .collect();
    assert_eq!(runs.len(), 1);
    let kept = std::fs::read_to_string(runs[0].path().join("output.log")).unwrap();
    assert!(!kept.contains("tok_live"), "{kept}");
    assert!(kept.contains(&reference.to_string()), "{kept}");
    w.finish().await;
}
