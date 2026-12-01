//! A lead's accept of work on a task it handed on under an earlier build, which kept one branch
//! and one worktree per agent, on the fake harness, real git and the real store
//! (tsk_01M8SEQPJ92MDE3N8FPM05ERA8). Platform, a manager under Tech that runs two tasks at once,
//! holds Feature A and hands Feature B on whole to Finisher. The log is then made as the earlier
//! build wrote it: Platform has no branch for B, its own branch `x100/<agent>` holds work of its
//! own, and its own worktree is gone, as the first start on per-task branches left it. Platform
//! accepts in a turn on A, both B itself and a part of B: the accept makes Platform's branch for
//! B from its own branch and merges there, and B goes up to Tech with all the work.

mod common;

use std::process::Command;

use common::*;
use x100_core::codebase::BranchStatus;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::task::{TaskEvent, TaskState, Verdict};
use x100_core::time::Timestamp;

/// When Coder writes the part, and when Finisher finishes B.
const PART_AT: Timestamp = Timestamp::from_millis(1_794_391_200_000);
const FINISH_AT: Timestamp = Timestamp::from_millis(1_794_394_800_000);

const SCRIPT: &str = r#"
[harness]
name = "fake-handed-on"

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

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { create_worker = { role = "Platform", charter = "Runs features, two at once.", manager = true, max_concurrency = 2 } }, save = "p" },
  { call = { delegate = { to = { child = "{{p.agent}}" }, task = { new = { title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{p.agent}}" }, task = { new = { title = "Feature B", ask = "Build feature B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { on = { report = "{{b.task}}" }, task = "{{input:Current task}}", progress = { note = "Platform has A and B.", done = 20 } } } },
]

# B is back with Platform once Finisher's work merged: Platform reports it to Tech. Before the
# turn on B's first arrival, whose words the item that brings it back repeats.
[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "it is back with you: when it is done" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Platform ships B." } } },
]

# Platform gives Coder a part of A, which the second test makes a part of B, and keeps A,
# waiting on a wake far off.
[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "A task for you: Feature A" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes parts." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part", ask = "Write the part.", attachments = [] } }, effort = "low" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "Keeping A.", done = 10 } } } },
]

# Platform hands B on whole.
[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "A task for you: Feature B" }
steps = [
  { call = { create_worker = { role = "Finisher", charter = "Finishes features." } }, save = "f" },
  { call = { delegate = { to = { child = "{{f.agent}}" }, task = { held = "{{input:Task}}" }, effort = "low" } } },
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Task}}", progress = { note = "Finisher has B.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "Coder wrote the part." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging the part.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "Finisher finished B." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Report on}}", progress = { note = "Merging B.", done = 70 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Platform ships B." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging B.", done = 80 } } } },
]

# Coder and Finisher wait for the clock, so the test can make the log the earlier build's first.
[[turn]]
when = { start_pack_contains = "ROLE: Finisher\n", input_contains = "A task for you: Feature B" }
steps = [
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Finish B now." } } } }, save = "go" },
  { call = { wait = { on = { job = "{{go.job}}" }, task = "{{input:Task}}", progress = { note = "Waiting to finish.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Finisher\n", input_contains = "Finish B now." }
steps = [
  { write = "finished.txt", content = "B, finished by Finisher\n" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Finisher finished B." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Write the part now." } } } }, save = "go" },
  { call = { wait = { on = { job = "{{go.job}}" }, task = "{{input:Task}}", progress = { note = "Waiting to write.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "Write the part now." }
steps = [
  { write = "part.txt", content = "the part, by Coder\n" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Coder wrote the part." } } },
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

fn run_git(dir: &std::path::Path, args: &[&str]) -> String {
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

fn titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// The task of the last driver `agent` started before it accepted `task`: the turn the accept
/// was made in, since Platform's only drivers in these runs are for tasks it holds or has a
/// branch for.
fn accepted_in(log: &[Envelope<ProjectEvent>], agent: AgentId, task: TaskId) -> Option<TaskId> {
    let mut last = None;
    for e in log {
        match &e.event {
            ProjectEvent::DriverStarted(d) if d.agent == agent => last = d.task,
            ProjectEvent::Task {
                task: t,
                event: TaskEvent::Reviewed(Verdict::Accept),
            } if *t == task && e.by == Actor::Agent(agent) => return last,
            _ => {}
        }
    }
    panic!("{agent} never accepted {task}")
}

fn files(dir: &std::path::Path, rev: &str) -> Vec<String> {
    run_git(dir, &["ls-tree", "--name-only", rev])
        .lines()
        .map(str::to_owned)
        .collect()
}

/// What the old layout made of the run so far.
struct OldLayout {
    tech: AgentId,
    platform: AgentId,
    a: TaskId,
    b: TaskId,
    part: TaskId,
    dir: std::path::PathBuf,
    git: x100_store::Git,
}

/// Runs until Coder and Finisher wait on the clock, then makes the log and the project's git as
/// the earlier build left them, and starts the daemon again on them. With `part_of_b`, the part
/// Platform gave Coder is a part of B in the log. With `own_worktree`, Platform's own worktree is
/// still there, with a file not committed, as a build before per-task branches left it, and the
/// first start on them moves it over.
async fn old_layout(w: &mut World, part_of_b: bool, own_worktree: bool) -> OldLayout {
    w.send("Ship two features").await;
    w.until("Coder and Finisher wait on the clock", |s| {
        ["Coder", "Finisher"].iter().all(|role| {
            s.agents()
                .find(|a| a.role == *role)
                .is_some_and(|a| !a.waits.is_empty())
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (tech, platform) = (agent(&s, "Tech"), agent(&s, "Platform"));
    let (a, b, part) = (
        titled(&s, "Feature A"),
        titled(&s, "Feature B"),
        titled(&s, "Part"),
    );
    let dir = w.project_dir();
    let git = x100_store::Git::new(dir.clone());

    // Where this build made Platform's branch for B, the earlier build brought Platform's own
    // branch up to date with Tech's.
    let log = w.log();
    let made: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::BranchCreated(br) if br.worker == platform && br.task == b => {
                Some((e.seq, br.clone()))
            }
            _ => None,
        })
        .collect();
    let [(made_at, made)] = made.as_slice() else {
        panic!("Platform's branch for B: {made:?}")
    };
    assert!(
        s.commits().iter().all(|c| c.branch != Some(made.id)),
        "nothing was committed to it"
    );
    let mut rewrites = vec![(
        made_at.0 as i64,
        serde_json::to_string(&ProjectEvent::BranchRefreshed {
            agent: platform,
            from: Party::Agent(tech),
            commit: made.base.clone(),
        })
        .unwrap(),
    )];
    if part_of_b {
        let opened = log
            .iter()
            .find(|e| matches!(&e.event, ProjectEvent::TaskOpened { task, .. } if task.id == part))
            .expect("the part's opening");
        let mut event = opened.event.clone();
        if let ProjectEvent::TaskOpened { task, .. } = &mut event {
            assert_eq!(task.parent, Some(a), "Platform gave Coder a part of A");
            task.parent = Some(b);
        }
        rewrites.push((opened.seq.0 as i64, serde_json::to_string(&event).unwrap()));
    }
    let worktree = git.task_worktree_path(platform, b);
    run_git(
        &dir,
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    run_git(&dir, &["branch", "-D", &made.name]);
    // Platform's own branch, with work of its own on it, and no worktree for it, as the first
    // start on per-task branches left it, or its worktree still there.
    let own = format!("x100/{platform}");
    let scratch = if own_worktree {
        git.worktree_path(platform)
    } else {
        dir.join(".x100").join("old-layout")
    };
    run_git(
        &dir,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &own,
            scratch.to_str().unwrap(),
            &made.base.0,
        ],
    );
    std::fs::write(scratch.join("earlier.txt"), "an earlier build's work\n").unwrap();
    run_git(&scratch, &["add", "earlier.txt"]);
    run_git(
        &scratch,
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
    if own_worktree {
        std::fs::write(scratch.join("uncommitted.txt"), "not committed before\n").unwrap();
    } else {
        run_git(
            &dir,
            &["worktree", "remove", "--force", scratch.to_str().unwrap()],
        );
    }
    w.restart_rewritten(|db| {
        for (seq, event) in &rewrites {
            let changed = db
                .execute(
                    "UPDATE events SET event = ?1 WHERE seq = ?2",
                    rusqlite::params![event, seq],
                )
                .expect("the event is rewritten");
            assert_eq!(changed, 1);
        }
    })
    .await;
    // The first start moves Platform's own worktree over as the loop begins, after the restart
    // returns.
    if own_worktree {
        w.until("the start gives Platform a branch for B", |s| {
            s.task_branches(b).any(|br| br.worker == platform)
        })
        .await;
    }
    let s = w.state();
    let platforms = s
        .task_branches(b)
        .filter(|br| br.worker == platform)
        .count();
    assert_eq!(
        platforms,
        usize::from(own_worktree),
        "Platform has a branch for B only from moving its own worktree over"
    );
    assert_eq!(
        s.task(part).and_then(|t| t.task.parent),
        Some(if part_of_b { b } else { a })
    );
    assert!(!git.worktree_path(platform).exists());
    assert_eq!(
        git.task_worktree_path(platform, b).exists(),
        own_worktree,
        "the start made B's branch with its worktree"
    );
    OldLayout {
        tech,
        platform,
        a,
        b,
        part,
        dir,
        git,
    }
}

/// Waits until `from`'s work on `task` merged or its merge failed, and fails on the second.
async fn merged(w: &World, task: TaskId, from: AgentId) {
    let failed = |s: &ProjectState| s.task(task).is_some_and(|t| t.conflict.is_some());
    w.until("the accept merged or failed", |s| {
        failed(s)
            || s.task_branches(task)
                .any(|br| br.worker == from && br.status == BranchStatus::Merged)
    })
    .await;
    let s = w.state();
    assert!(
        !failed(&s),
        "the accept merged: {:?}\n{}",
        s.task(task).and_then(|t| t.conflict.clone()),
        w.summary()
    );
}

/// Platform's accept of `task` was made in its turn on `in_turn_on`, and merged onto Platform's
/// new branch for B, which has the earlier build's work and `file`.
fn onto_new_branch(w: &World, o: &OldLayout, task: TaskId, in_turn_on: TaskId, file: &str) {
    let s = w.state();
    let turn = accepted_in(&w.log(), o.platform, task);
    assert_eq!(
        turn,
        Some(in_turn_on),
        "Platform accepted in its turn on {in_turn_on}"
    );
    let branch = format!("x100/{}-{}", o.platform, o.b);
    assert!(
        s.task_branches(o.b)
            .any(|br| br.worker == o.platform && br.name == branch),
        "the accept recorded Platform's branch for B"
    );
    let on = files(&o.dir, &branch);
    for file in ["earlier.txt", file] {
        assert!(on.iter().any(|f| f == file), "{file} on {branch}: {on:?}");
    }
}

/// B is back with Platform, which reports it, and Tech's accept takes all of `expected`.
async fn up_to_tech(w: &World, o: &OldLayout, expected: &[&str]) {
    w.until("B is merged into Tech's branch", |s| {
        s.task(o.b)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let up = branch_of(&w.state(), o.tech);
    let on = files(&o.dir, &up);
    for file in expected {
        assert!(on.iter().any(|f| f == file), "{file} on {up}: {on:?}");
    }
    assert!(
        !o.git.worktree_path(o.platform).exists(),
        "nothing made Platform's own worktree again"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leads_accept_of_a_task_it_handed_on_under_one_branch_per_agent_merges_onto_a_new_branch()
{
    let mut w = World::new(Setup::new(SCRIPT)).await;
    let o = old_layout(&mut w, false, false).await;
    let (coder, finisher) = (agent(&w.state(), "Coder"), agent(&w.state(), "Finisher"));
    // The part is A's here, and merges onto Platform's branch for A first.
    w.clock_to(PART_AT).await;
    merged(&w, o.part, coder).await;
    w.settle().await;
    w.clock_to(FINISH_AT).await;
    merged(&w, o.b, finisher).await;
    onto_new_branch(&w, &o, o.b, o.a, "finished.txt");
    up_to_tech(&w, &o, &["earlier.txt", "finished.txt"]).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leads_accept_of_a_part_of_a_task_it_handed_on_merges_onto_a_new_branch_for_that_task() {
    let mut w = World::new(Setup::new(SCRIPT)).await;
    let o = old_layout(&mut w, true, false).await;
    let (coder, finisher) = (agent(&w.state(), "Coder"), agent(&w.state(), "Finisher"));
    w.clock_to(PART_AT).await;
    merged(&w, o.part, coder).await;
    onto_new_branch(&w, &o, o.part, o.a, "part.txt");
    w.settle().await;
    // B's own accept then finds the branch the part's made, and merges there too, in a turn on B,
    // which that branch makes Platform's again.
    w.clock_to(FINISH_AT).await;
    merged(&w, o.b, finisher).await;
    let s = w.state();
    let made = s
        .task_branches(o.b)
        .filter(|br| br.worker == o.platform)
        .count();
    assert_eq!(made, 1, "one branch of Platform's for B");
    onto_new_branch(&w, &o, o.b, o.b, "finished.txt");
    up_to_tech(&w, &o, &["earlier.txt", "part.txt", "finished.txt"]).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_on_per_task_branches_gives_a_lead_a_branch_for_a_task_it_handed_on() {
    let mut w = World::new(Setup::new(SCRIPT)).await;
    let o = old_layout(&mut w, false, true).await;
    let (coder, finisher) = (agent(&w.state(), "Coder"), agent(&w.state(), "Finisher"));
    let branch = format!("x100/{}-{}", o.platform, o.b);
    let on = files(&o.dir, &branch);
    for file in ["earlier.txt", "uncommitted.txt"] {
        assert!(on.iter().any(|f| f == file), "{file} on {branch}: {on:?}");
    }
    // The part is A's, and merges onto Platform's branch for A first; then B's accept merges
    // onto the branch the start made, in a turn on B.
    w.clock_to(PART_AT).await;
    merged(&w, o.part, coder).await;
    w.settle().await;
    w.clock_to(FINISH_AT).await;
    merged(&w, o.b, finisher).await;
    onto_new_branch(&w, &o, o.b, o.b, "finished.txt");
    up_to_tech(&w, &o, &["earlier.txt", "uncommitted.txt", "finished.txt"]).await;
    w.finish().await;
}
