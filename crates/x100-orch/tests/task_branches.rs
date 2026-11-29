//! A task handed on whole between two agents that each run several tasks at once, on the fake
//! harness, real git and the real store. Platform, a manager worker under Tech with
//! `max_concurrency = 2`, starts Feature A and Feature B on branches of their own and hands each
//! on whole to its worker Coder, which also runs two at once. Each agent's work on a task stays on
//! a branch of its own, and each merge carries only its own task's commits, read by commit from
//! git and the log's commit records, not by file name.

mod common;

use std::collections::BTreeSet;
use std::process::Command;

use common::*;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-branches"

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
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Ship two features", ask = "Ship features A and B.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { call = { wait = { on = { report = "{{epic.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships both features.", done = 10 } } } },
]

# Tech makes Platform, a manager that runs two tasks at once, and gives it Feature A.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { create_worker = { role = "Platform", charter = "Runs features, two at once.", manager = true, max_concurrency = 2 } }, save = "p" },
  { call = { delegate = { to = { child = "{{p.agent}}" }, task = { new = { level = "task", produces = ["code"], title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { on = { report = "{{a.task}}" }, task = "{{input:Current task}}", progress = { note = "Platform has A.", done = 20 } } } },
]

# Back with Platform after its merge: Platform reports it to Tech. First, so the task coming back
# is not taken for the task arriving.
[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "it is back with you" }
repeat = true
steps = [
  # Long enough for both of Coder's merges into Platform to land first, so a merge that takes
  # more than its own task's work shows.
  { sleep_ms = 1500 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Platform ships it." } } },
]

# Platform starts A itself, makes Coder, says who it is, and hands A on whole.
[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "a_platform.txt", content = "A, begun by Platform\n" },
  { call = { create_worker = { role = "Coder", charter = "Writes features, two at once.", manager = false, max_concurrency = 2 } }, save = "c" },
  { call = { comment = { on = "{{input:Task}}", body = "Coder is ready.\nCoder: {{c.agent}}" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { held = "{{input:Task}}" }, effort = "low" } } },
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Task}}", progress = { note = "Coder has A.", done = 30 } } } },
]

# Tech gives Platform Feature B, naming Coder in its ask.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder is ready." }
steps = [
  { call = { delegate = { to = { child = "{{p.agent}}" }, task = { new = { level = "task", produces = ["code"], title = "Feature B", ask = "Build feature B.\nCoder: {{input:Coder}}", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { on = { report = "{{b.task}}" }, task = "{{input:Current task}}", progress = { note = "Platform has A and B.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "A task for you: Feature B" }
steps = [
  { write = "b_platform.txt", content = "B, begun by Platform\n" },
  { call = { delegate = { to = { child = "{{input:Coder}}" }, task = { held = "{{input:Task}}" }, effort = "low" } } },
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Task}}", progress = { note = "Coder has B.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { sleep_ms = 100 },
  { write = "a_coder.txt", content = "A, finished by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature B" }
steps = [
  { sleep_ms = 100 },
  { write = "b_coder.txt", content = "B, finished by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished B." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Platform\n", input_contains = "Coder finished" }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Report on}}", progress = { note = "Merging Coder's work.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Platform ships it." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging Platform's work.", done = 70 } } } },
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

fn git(dir: &std::path::Path, args: &[&str]) -> String {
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

/// Where the branch a merge landed on was before it: the entry before `merge` in the reflog of
/// the first `x100/` branch that `merge` moved.
fn before(dir: &std::path::Path, merge: &str) -> String {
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

fn task_titled(s: &x100_core::fold::ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_handed_on_between_agents_running_several_tasks_keeps_each_agents_work_apart() {
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    let w = World::new(setup).await;
    w.send("Ship two features").await;
    let merged_twice = |s: &x100_core::fold::ProjectState, task: TaskId| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    };
    w.until("both features are merged into Tech's branch", |s| {
        let titled = |title: &str| s.tasks().find(|t| t.task.title == title).map(|t| t.task.id);
        matches!((titled("Feature A"), titled("Feature B")), (Some(a), Some(b)) if merged_twice(s, a) && merged_twice(s, b))
    })
    .await;
    let s = w.state();
    let platform = agent(&s, "Platform");
    let coder = agent(&s, "Coder");
    let (a, b) = (task_titled(&s, "Feature A"), task_titled(&s, "Feature B"));
    let dir = w.project_dir();

    // Each agent's work on each task is on a branch of its own.
    for task in [a, b] {
        let holders: BTreeSet<AgentId> = s.task_branches(task).map(|br| br.worker).collect();
        assert_eq!(
            holders,
            BTreeSet::from([platform, coder]),
            "{task} has a branch for each agent that worked on it: {:?}",
            s.task_branches(task)
                .map(|br| (&br.name, br.worker))
                .collect::<Vec<_>>()
        );
        let names: BTreeSet<&str> = s.task_branches(task).map(|br| br.name.as_str()).collect();
        assert_eq!(names.len(), 2, "two agents, two branches: {names:?}");
    }
    for c in s.commits().iter().filter(|c| c.task.is_some()) {
        let on = c
            .branch
            .and_then(|id| s.branch(id))
            .unwrap_or_else(|| panic!("commit {} is on no recorded branch", c.hash.0));
        assert_eq!(
            (on.worker, on.task),
            (c.worker, c.task.unwrap()),
            "{}'s commit {} on {:?} is on {}, a branch of {} for {}",
            c.worker,
            c.hash.0,
            c.task,
            on.name,
            on.worker,
            on.task
        );
    }

    // Each merge carries its own task's commits only.
    let task_of = |hash: &str| {
        s.commits()
            .iter()
            .find(|c| c.hash.0 == hash)
            .and_then(|c| c.task)
    };
    let merges: Vec<(TaskId, CommitId)> = w
        .log()
        .into_iter()
        .filter_map(|e| match e.event {
            x100_core::event::ProjectEvent::Task {
                task,
                event: x100_core::task::TaskEvent::Merged { commit },
            } => Some((task, commit)),
            _ => None,
        })
        .collect();
    for task in [a, b] {
        assert_eq!(
            merges.iter().filter(|(t, _)| *t == task).count(),
            2,
            "{task} merged from Coder into Platform, then from Platform into Tech"
        );
    }
    // Coder's work lands on Platform's branch for its task, and on no branch of the other task.
    let is_in = |commit: &str, branch: &str| {
        Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["merge-base", "--is-ancestor", commit, branch])
            .status()
            .expect("git runs")
            .success()
    };
    for (task, other) in [(a, b), (b, a)] {
        let (_, lower) = merges.iter().find(|(t, _)| *t == task).unwrap();
        let mine = s
            .task_branches(task)
            .find(|br| br.worker == platform)
            .unwrap_or_else(|| panic!("Platform has no branch for {task}"));
        assert!(
            is_in(&lower.0, &mine.name),
            "Coder's merge of {task} ({}) is not on Platform's branch for it, {}",
            lower.0,
            mine.name
        );
        for br in s.task_branches(other) {
            assert!(
                !is_in(&lower.0, &br.name),
                "Coder's merge of {task} ({}) is on {}, a branch of {other}",
                lower.0,
                br.name
            );
        }
    }
    for (task, merge) in &merges {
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
    w.finish().await;
}
