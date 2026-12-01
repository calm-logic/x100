//! A worker that runs one task at a time, on the fake harness, real git and the real store. Tech
//! gives Coder, which has one slot, Feature A and then Feature B. Coder works on each in a
//! worktree and on a branch of its own, one after the other, and each accept merges only its own
//! task's commits, read by commit from git and the log's commit records, whichever merge lands
//! first, and a task delegated while the slot is taken waits in Coder's queue. A done task's
//! worktree goes once no driver works in it. A daemon that stops mid-task
//! takes each open task up again by itself, and a first start on an earlier build's layout, one
//! branch per agent, carries the agent's uncommitted work into its open task's branch.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use common::*;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;

const HEAD: &str = r#"
[harness]
name = "fake-one-slot"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship two features" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship two features", ask = "Ship features A and B.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { call = { wait = { on = { report = "{{epic.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships both features.", done = 10 } } } },
]

# Nothing more to do once a merge is over: each waits on a wake far off.
[[turn]]
when = { input_contains = "Your wait is over" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Done here.", done = 90 } } } },
]
"#;

/// Tech accepts `{F}`, the task Coder finished second, first: it holds the report on `{S}` until
/// `{F}`'s is in, and accepts `{S}` once `{F}`'s merge has landed. The reports may come in one
/// turn or two.
const REVIEW: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder finished {F}." }
steps = [
  { call = { review = { task = "{{{f}.task}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{{f}.task}}" }, task = "{{input:Current task}}", progress = { note = "Merging {F}.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder finished {S}." }
steps = [
  { call = { wait = { on = { report = "{{{f}.task}}" }, task = "{{input:Current task}}", progress = { note = "{S} waits for {F}.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
steps = [
  { call = { review = { task = "{{{s}.task}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{{s}.task}}" }, task = "{{input:Current task}}", progress = { note = "Merging {S}.", done = 60 } } } },
]
"#;

/// Tech makes Coder, with one slot, and gives it both features; `{B}` is Feature B's priority.
const DELEGATE: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes features, one at a time." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature B", ask = "Build feature B.", attachments = [] } }, effort = "low", priority = "{B}" } }, save = "b" },
  { call = { wait = { on = { report = "{{a.task}}" }, task = "{{input:Current task}}", progress = { note = "Coder has A and B.", done = 30 } } } },
]
"#;

const CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a.txt", content = "A, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature B" }
repeat = true
steps = [
  { write = "b.txt", content = "B, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished B." } } },
]
"#;

/// The script for Feature B at `b_priority`, Tech accepting `first` first, of "A" and "B".
fn script(b_priority: &str, first: &str) -> String {
    let second = if first == "A" { "B" } else { "A" };
    let review = REVIEW
        .replace("{F}", first)
        .replace("{S}", second)
        .replace("{f}", &first.to_lowercase())
        .replace("{s}", &second.to_lowercase());
    // Tech's turns on the reports come before the turn that ends every wait.
    format!(
        "{}{review}{}{}{CODER}",
        &HEAD[..HEAD.find("# Nothing more").unwrap()],
        &HEAD[HEAD.find("# Nothing more").unwrap()..],
        DELEGATE.replace("{B}", b_priority)
    )
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn is_in(dir: &Path, commit: &str, rev: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["merge-base", "--is-ancestor", commit, rev])
        .status()
        .expect("git runs")
        .success()
}

/// Where the branch a merge landed on was before it: the entry before `merge` in the reflog of
/// the first `x100/` branch that `merge` moved.
fn before(dir: &Path, merge: &str) -> String {
    let refs = git(
        dir,
        &["for-each-ref", "--format=%(refname)", "refs/heads/x100"],
    );
    for r in refs.lines() {
        let moves = git(dir, &["log", "-g", "--format=%H", r]);
        let moves: Vec<&str> = moves.lines().collect();
        if let Some(at) = moves.iter().position(|h| *h == merge)
            && let Some(was) = moves.get(at + 1)
        {
            return (*was).to_owned();
        }
    }
    panic!("no branch's reflog has the merge {merge}")
}

/// An agent's drivers in the order they started.
fn drivers_of(s: &ProjectState, agent: AgentId) -> Vec<&x100_core::fold::DriverRecord> {
    s.agent(agent)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d))
        .collect()
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn done(s: &ProjectState, title: &str) -> bool {
    task_titled(s, title)
        .and_then(|t| s.task(t))
        .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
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

/// The merges of Coder's work into Tech's, in the order they landed.
fn coder_merges(w: &World, coder: AgentId) -> Vec<(TaskId, CommitId)> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            x100_core::event::ProjectEvent::Task {
                task,
                event: x100_core::task::TaskEvent::Merged { commit },
            } => Some((task, commit)),
            _ => None,
        })
        .filter(|(t, _)| {
            s.task(*t)
                .and_then(|r| r.state.assignment())
                .is_some_and(|a| a.assignee == coder)
        })
        .collect()
}

/// Each of Coder's tasks is on a branch of its own, each of its commits on the branch of the task
/// it was for, and each merge carries that task's commits and no other's.
fn each_merge_carries_its_own_task(w: &World, coder: AgentId, merges: &[(TaskId, CommitId)]) {
    let s = w.state();
    let dir = w.project_dir();
    let (a, b) = (
        task_titled(&s, "Feature A").unwrap(),
        task_titled(&s, "Feature B").unwrap(),
    );
    let names: BTreeSet<&str> = [a, b]
        .iter()
        .flat_map(|t| s.task_branches(*t))
        .filter(|br| br.worker == coder)
        .map(|br| br.name.as_str())
        .collect();
    assert_eq!(
        names.len(),
        2,
        "a branch of Coder's for each task: {names:?}"
    );
    let commits: Vec<_> = s.commits().iter().filter(|c| c.worker == coder).collect();
    assert!(!commits.is_empty(), "Coder's work is in commits");
    for c in &commits {
        let on = c
            .branch
            .and_then(|id| s.branch(id))
            .unwrap_or_else(|| panic!("commit {} is on no recorded branch", c.hash.0));
        assert_eq!(
            (on.worker, Some(on.task)),
            (c.worker, c.task),
            "commit {} for {:?} is on {}",
            c.hash.0,
            c.task,
            on.name
        );
    }
    let task_of = |hash: &str| {
        commits
            .iter()
            .find(|c| c.hash.0 == hash)
            .and_then(|c| c.task)
    };
    assert_eq!(merges.len(), 2, "one merge for each task: {merges:?}");
    for (task, merge) in merges {
        let was = before(&dir, &merge.0);
        let carried = git(&dir, &["rev-list", &format!("{was}..{}", merge.0)]);
        let tasks: BTreeSet<TaskId> = carried.lines().filter_map(task_of).collect();
        assert_eq!(
            tasks,
            BTreeSet::from([*task]),
            "the merge of {task} ({}) carries the commits of {tasks:?}",
            merge.0
        );
    }
    // The other task's file is not in a merge until its own merge brings it.
    let (first, second) = (&merges[0], &merges[1]);
    let file = |t: TaskId| if t == a { "a.txt" } else { "b.txt" };
    let listed = git(&dir, &["ls-tree", "--name-only", &first.1.0]);
    assert!(listed.lines().any(|f| f == file(first.0)), "{listed}");
    assert!(
        !listed.lines().any(|f| f == file(second.0)),
        "the first merge, of {}, has the other task's file: {listed}",
        first.0
    );
    assert!(
        is_in(&dir, &first.1.0, &second.1.0),
        "both land on one branch"
    );
}

async fn two_tasks_in_turn(
    b_priority: &str,
    first: &str,
) -> (World, AgentId, Vec<(TaskId, CommitId)>) {
    let script = script(b_priority, first);
    let w = World::new(Setup::new(&script)).await;
    w.send("Ship two features").await;
    w.until("both features are merged into Tech's branch", |s| {
        done(s, "Feature A") && done(s, "Feature B")
    })
    .await;
    let coder = w.agent("Coder");
    let merges = coder_merges(&w, coder);
    each_merge_carries_its_own_task(&w, coder, &merges);
    // Each driver on one task: Coder's own worktree was never made.
    let git = x100_store::Git::new(w.project_dir());
    assert!(!git.worktree_path(coder).exists());
    (w, coder, merges)
}

/// Coder works on its tasks in `order`, one driver after the other, and Tech's merges land in
/// the other order.
fn worked_and_merged(w: &World, coder: AgentId, merges: &[(TaskId, CommitId)], order: [&str; 2]) {
    let s = w.state();
    let worked: Vec<TaskId> = order.iter().map(|t| task_titled(&s, t).unwrap()).collect();
    let drivers = drivers_of(&s, coder);
    assert_eq!(
        drivers.iter().map(|d| d.driver.task).collect::<Vec<_>>(),
        worked.iter().map(|t| Some(*t)).collect::<Vec<_>>(),
        "a driver for each task, in turn"
    );
    assert!(drivers[0].ended.is_some_and(|e| e <= drivers[1].started));
    assert_eq!(
        merges.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        [worked[1], worked[0]],
        "the task worked second merges first"
    );
    // The first task is done and its driver ended when the second's started, so its worktree is
    // gone; its branch stays.
    let git = x100_store::Git::new(w.project_dir());
    assert!(
        !git.task_worktree_path(coder, worked[0]).exists(),
        "the first task's worktree is removed"
    );
    assert!(
        git.resolve(&format!("x100/{coder}-{}", worked[0])).is_ok(),
        "the first task's branch stays"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_slot_worker_does_two_tasks_in_turn_and_each_accept_merges_only_its_own() {
    let (w, coder, merges) = two_tasks_in_turn("normal", "B").await;
    worked_and_merged(&w, coder, &merges, ["Feature A", "Feature B"]);
    w.finish().await;
}

/// A has Coder's one slot from the moment it is delegated, so B, urgent as it is, waits in
/// Coder's queue until A is reported.
#[tokio::test(flavor = "multi_thread")]
async fn an_urgent_task_waits_for_a_busy_one_slot_worker_and_each_accept_still_merges_only_its_own()
{
    let (w, coder, merges) = two_tasks_in_turn("urgent", "B").await;
    worked_and_merged(&w, coder, &merges, ["Feature A", "Feature B"]);
    let b = task_titled(&w.state(), "Feature B").unwrap();
    assert!(
        w.log().iter().any(|e| matches!(
            &e.event,
            x100_core::event::ProjectEvent::TaskOpened {
                task,
                opening: x100_core::task::Opening::Queued(_),
            } if task.id == b
        )),
        "B was queued"
    );
    w.finish().await;
}

/// Coder's first turn on A stops mid-command when the daemon stops; the driver that takes it up
/// again after the restart is told so, and reports.
const RESTART_CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a2.txt", content = "A, after the restart\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A after the restart." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "a.txt", content = "A, before the restart\n" },
  { run = "sleep 600" },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature B" }
repeat = true
steps = [
  { write = "b.txt", content = "B, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished B." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_mid_task_a_one_slot_worker_takes_up_both_its_tasks_in_turn() {
    let script = format!("{HEAD}{}{RESTART_CODER}", DELEGATE.replace("{B}", "normal"));
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Ship two features").await;
    let wrote = |s: &ProjectState| {
        let (Some(a), Some(coder)) = (
            task_titled(s, "Feature A"),
            s.agents().find(|x| x.role == "Coder").map(|x| x.id),
        ) else {
            return false;
        };
        let git = x100_store::Git::new(s.project().unwrap().code_dir.clone().unwrap());
        git.task_worktree_path(coder, a).join("a.txt").exists()
    };
    // The file is written with nothing in the log after it, so it is looked for, not followed.
    let since = std::time::Instant::now();
    while !wrote(&w.state()) {
        assert!(
            since.elapsed() < std::time::Duration::from_secs(60),
            "Coder never began A\n{}",
            w.summary()
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let coder = w.agent("Coder");
    w.restart().await;
    w.until("both features are reported", |s| {
        reported(s, "Feature A") && reported(s, "Feature B")
    })
    .await;
    let s = w.state();
    let (a, b) = (
        task_titled(&s, "Feature A").unwrap(),
        task_titled(&s, "Feature B").unwrap(),
    );
    let drivers = drivers_of(&s, coder);
    assert_eq!(
        drivers.iter().map(|d| d.driver.task).collect::<Vec<_>>(),
        [Some(a), Some(a), Some(b)],
        "A, A again after the restart, then B"
    );
    assert!(matches!(
        &drivers[1].driver.why,
        x100_core::driver::StartReason::Handoff(h) if h.replaces == drivers[0].driver.id
    ));
    // Nothing the first driver wrote was lost.
    let a_head = format!("x100/{coder}-{a}");
    let dir = w.project_dir();
    let listed = git(&dir, &["ls-tree", "--name-only", &a_head]);
    assert!(listed.lines().any(|f| f == "a.txt"), "{listed}");
    assert!(listed.lines().any(|f| f == "a2.txt"), "{listed}");
    w.finish().await;
}

/// Tech's turn on its task stops mid-command, so Coder's task waits for a driver while the test
/// lays out what an earlier build left: one branch and worktree for all of Coder's tasks, with
/// work committed and work not.
const OLD_LAYOUT: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "Ship two features" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "Coder has A.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes features, one at a time." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { run = "sleep 600" },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a.txt", content = "A, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_on_one_branch_per_agent_carries_its_uncommitted_work_into_its_tasks_branch()
{
    let script = format!("{HEAD}{OLD_LAYOUT}");
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Ship two features").await;
    w.until("A is delegated", |s| task_titled(s, "Feature A").is_some())
        .await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    let a = task_titled(&s, "Feature A").unwrap();
    let dir = w.project_dir();
    let store = x100_store::Git::new(dir.clone());
    assert!(
        !store.task_worktree_path(coder, a).exists(),
        "Coder has not started on A"
    );
    // The earlier build's layout: Coder's own branch from main, a commit on it, and a file not
    // committed.
    let own = store.worktree_path(coder);
    let main = git(&dir, &["rev-parse", "HEAD"]);
    git(
        &dir,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("x100/{coder}"),
            own.to_str().unwrap(),
            &main,
        ],
    );
    std::fs::write(own.join("committed.txt"), "committed before\n").unwrap();
    git(&own, &["add", "committed.txt"]);
    git(
        &own,
        &[
            "-c",
            "user.name=old",
            "-c",
            "user.email=old@x100",
            "commit",
            "-qm",
            "an earlier build's work",
        ],
    );
    std::fs::write(own.join("uncommitted.txt"), "not committed before\n").unwrap();

    w.restart().await;
    w.until("A is reported", |s| reported(s, "Feature A")).await;
    let s = w.state();
    let branch = format!("x100/{coder}-{a}");
    assert!(
        s.task_branches(a)
            .any(|b| b.worker == coder && b.name == branch),
        "A's branch is recorded"
    );
    let listed = git(&dir, &["ls-tree", "--name-only", &branch]);
    for file in ["committed.txt", "uncommitted.txt", "a.txt"] {
        assert!(listed.lines().any(|f| f == file), "{file}: {listed}");
    }
    assert!(
        !own.exists(),
        "Coder's own worktree went once its work was on A's branch"
    );
    assert!(
        store.resolve(&format!("x100/{coder}")).is_ok(),
        "Coder's own branch stays"
    );
    w.finish().await;
}
