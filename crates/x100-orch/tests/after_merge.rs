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
use x100_core::thread::ItemBody;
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

const LEAD: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Change " }
repeat = true
steps = [
  { call = { delegate = { name = "Coder {{input:Current task}}", task = { new = { title = "Write it", ask = "One file.", attachments = [] } }, effort = "low" } }, save = "job" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With a coder.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write it" }
repeat = true
steps = [
  { write = "{{input:Task}}.txt", content = "work\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Written." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done.", no_evidence = "This test has no browser." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

const TEAM_LEAD: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Ship it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { name = "Site", task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the site" }
steps = [
  { write = "site.html", content = "<p>Fernleaf</p>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Site written." }
steps = [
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

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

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

const NOTICE: &str = "The command the builder set to run after merges";

fn read_by_the_lead(w: &World, text: &str) -> Vec<String> {
    let page = w.store.threads.read_agent(w.lead, None, 500).unwrap();
    page.into_iter()
        .filter_map(|(_, item)| match item.body {
            ItemBody::Input { text: given, .. } if given.contains(text) => Some(given),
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

async fn looks_scheduled_soon(w: &World, n: usize) -> usize {
    for _ in 0..500 {
        if looks_scheduled(w) >= n {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    looks_scheduled(w)
}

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

async fn line_written(path: &Path) {
    let until = std::time::Instant::now() + WAIT;
    while !std::fs::read_to_string(path).is_ok_and(|text| text.ends_with('\n')) {
        assert!(
            std::time::Instant::now() < until,
            "no complete line in {}",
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_builder_sets_the_command_and_only_the_daemon_records_a_run() {
    let w = world(LEAD).await;
    let lead = w.lead;
    let setting = ProjectEvent::SettingChanged(SettingChange::AfterMerge(Some(on_host(
        "make install".into(),
    ))));
    for by in [Actor::Agent(lead), Actor::Daemon] {
        assert!(
            w.store.log.append(by, setting.clone()).is_err(),
            "the log refuses the command from {by:?}"
        );
    }
    let cleared = ProjectEvent::SettingChanged(SettingChange::AfterMerge(None));
    assert!(w.store.log.append(Actor::Agent(lead), cleared).is_err());
    let start = ProjectEvent::AfterMergeStarted(AfterMergeStart {
        commit: CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()),
        command: "make install".into(),
        on_host: true,
        timeout: Duration::from_secs(60),
        by_hand: true,
    });
    for by in [Actor::Agent(lead), Actor::Builder] {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_into_main_runs_the_command_once_on_the_new_main() {
    let w = world(LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    let commit = merge(&w, 1).await;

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

    w.clock_to(merged_at + 3 * QUIET).await;
    w.settle().await;
    assert_eq!(starts(&w).len(), 1);
    assert_eq!(lines(&ran).len(), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merges_close_together_are_run_once_on_the_newest() {
    let w = world(LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    let t = w.clock.now();
    let mut last = merge(&w, 1).await;
    for n in 2..=3 {
        w.clock_to(t + MINUTE * (n - 1)).await;
        last = merge(&w, n).await;
    }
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merges_during_a_run_are_run_once_after_it_on_the_newest() {
    let w = world(LEAD).await;
    let (ran, go) = (file(&w, "ran"), file(&w, "go"));
    set(&w, Some(on_host(recording(&ran, Some(&go)))));
    let first = merge(&w, 1).await;
    let t = w.clock.now();
    w.clock_to(t + QUIET).await;
    w.until("the first run is under way", running).await;
    line_written(&ran).await;

    merge(&w, 2).await;
    let newest = merge(&w, 3).await;
    w.clock_to(t + QUIET * 3).await;
    assert_eq!(starts(&w).len(), 1, "one run at a time");

    std::fs::write(&go, "").unwrap();
    ended(&w, 1).await;
    w.clock_to(t + QUIET * 4).await;
    ended(&w, 2).await;
    let commits: Vec<CommitId> = starts(&w).into_iter().map(|s| s.commit).collect();
    assert_eq!(commits, vec![first.clone(), newest.clone()]);
    assert_eq!(lines(&ran), vec![first.0, newest.0]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workers_task_its_delegator_accepts_lands_on_main_and_runs_the_command() {
    let w = world(TEAM_LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    w.send("Ship it").await;
    w.until("the worker's work has landed on main", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;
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
    ended(&w, 1).await;
    let (commit, outcome, output) = ends(&w).remove(0);
    assert_eq!(outcome, AfterMergeOutcome::Passed, "{output}");
    assert_eq!(starts(&w)[0].commit, commit);
    assert_eq!(lines(&ran)[0], commit.0);
    assert!(
        x100_store::Git::new(w.project_dir())
            .is_ancestor(&site, &commit)
            .unwrap(),
        "the command ran on {commit:?} without the worker's landing {site:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_that_fails_waits_for_the_builder_until_one_passes() {
    let w = world(LEAD).await;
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
    let card = w.open_card(x100_core::fold::Key::AfterMerge);
    w.settle().await;
    let read = read_by_the_lead(&w, NOTICE);
    assert_eq!(read.len(), 1, "{read:?}");
    assert!(
        read[0].contains("failed with exit code 3")
            && read[0].contains(&commit.0)
            && read[0].contains("broken"),
        "{read:?}"
    );

    set(&w, Some(on_host("true".into())));
    assert!(
        w.state()
            .waiting()
            .iter()
            .any(|i| matches!(i.kind, WaitingKind::AfterMerge { .. })),
        "a new command alone does not clear it"
    );
    assert_eq!(
        w.open_card(x100_core::fold::Key::AfterMerge).item_id,
        card.item_id
    );
    let ran = w.orch.run_after_merge(w.project).await.expect("it runs");
    assert_eq!(ran, commit);
    ended(&w, 2).await;
    assert_eq!(ends(&w)[1].1, AfterMergeOutcome::Passed);
    assert!(starts(&w)[1].by_hand);
    w.settle().await;
    assert_eq!(
        read_by_the_lead(&w, NOTICE).len(),
        1,
        "a run that passes wakes nobody"
    );
    assert!(
        !w.state()
            .waiting()
            .iter()
            .any(|i| matches!(i.kind, WaitingKind::AfterMerge { .. })),
        "{:?}",
        w.state().waiting()
    );
    w.settled_card(&card, None, x100_core::need::How::RanAgain);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_past_its_limit_is_stopped_with_what_it_started() {
    let w = world(LEAD).await;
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
    line_written(&child).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_run_prints_is_cut_of_credential_values() {
    let secret = x100_vault::SecretValue::from("tok_live_0123456789abcdef");
    let reference = CredentialRef::from_u128(7);
    let redactor = x100_vault::Redactor::for_values(&[(reference, &secret)]);
    let w = world_with(LEAD, redactor).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_a_release_pipeline_the_after_merge_run_is_still_cut_of_credential_values() {
    use x100_core::pipeline::{Stage, StageEnvironment};

    let secret = x100_vault::SecretValue::from("tok_live_0123456789abcdef");
    let reference = CredentialRef::from_u128(7);
    let redactor = x100_vault::Redactor::for_values(&[(reference, &secret)]);
    let w = world_with(LEAD, redactor).await;
    let ship = Stage {
        name: "ship".into(),
        command: "echo staging".into(),
        environment: StageEnvironment::Staging,
        needs_yes: true,
    };
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::Pipeline(vec![ship.clone()])),
        )
        .expect("the builder's pipeline is taken");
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
    let runs: Vec<_> = std::fs::read_dir(w.store.dir.join("after-merge"))
        .expect("the runs' directory")
        .flatten()
        .collect();
    assert_eq!(runs.len(), 1);
    let kept = std::fs::read_to_string(runs[0].path().join("output.log")).unwrap();
    assert!(!kept.contains("tok_live"), "{kept}");
    assert!(kept.contains(&reference.to_string()), "{kept}");
    let stages = w
        .store
        .log
        .with_state(|s| s.project().unwrap().settings.stages());
    assert_eq!(
        stages.len(),
        2,
        "the after-merge command is read first, then the pipeline"
    );
    assert_eq!(stages[1], ship);
    w.finish().await;
}

fn commit_externally(dir: &Path, file: &str, body: &str) -> CommitId {
    std::fs::write(dir.join(file), body).unwrap();
    for args in [
        &["add", file][..],
        &[
            "-c",
            "user.name=ext",
            "-c",
            "user.email=ext@example.com",
            "commit",
            "-q",
            "-m",
            "external commit",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?} failed");
    }
    x100_store::Git::new(dir)
        .resolve("HEAD")
        .expect("main's head")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_that_is_an_ancestor_of_a_covered_commit_is_not_run_again() {
    let w = world(LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));
    let older = merge(&w, 1).await;
    let merged_at = w
        .state()
        .project()
        .unwrap()
        .after_merge
        .merged
        .clone()
        .unwrap()
        .1;

    let newer = commit_externally(&w.project_dir(), "outside.txt", "from another machine\n");
    assert_ne!(older, newer);
    let ran_head = w.orch.run_after_merge(w.project).await.expect("it runs");
    assert_eq!(ran_head, newer);
    ended(&w, 1).await;

    w.clock_to(merged_at + QUIET * 2).await;
    w.settle().await;
    assert_eq!(
        starts(&w).into_iter().map(|s| s.commit).collect::<Vec<_>>(),
        vec![newer.clone()]
    );
    assert_eq!(lines(&ran), vec![newer.0]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_made_outside_x100_does_not_run_automatically_until_run_by_hand() {
    let w = world(LEAD).await;
    let ran = file(&w, "ran");
    set(&w, Some(on_host(recording(&ran, None))));

    let external = commit_externally(&w.project_dir(), "external.txt", "pushed elsewhere\n");
    w.clock_to(w.clock.now() + QUIET * 3).await;
    w.settle().await;
    assert!(starts(&w).is_empty(), "external commits do not auto-run");
    assert!(lines(&ran).is_empty());

    let ran_head = w.orch.run_after_merge(w.project).await.expect("it runs");
    assert_eq!(ran_head, external);
    ended(&w, 1).await;
    assert_eq!(lines(&ran), vec![external.0]);
    w.finish().await;
}
