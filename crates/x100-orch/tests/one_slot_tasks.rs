mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use common::*;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;
use x100_core::thread::ItemBody;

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
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Ship two features" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Ship two features", ask = "Ship features A and B.", attachments = [] } }, effort = "medium" } }, save = "epic" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech ships both features.", done = 10 } } } },
]

"#;

const REVIEW: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Coder finished B." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Merged A, then B.", done = 60 } } } },
]
"#;

const DELEGATE: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has A.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Coder finished A." }
steps = [
  { call = { delegate = { reuse = "{{a.run}}", task = { new = { title = "Feature B", ask = "Build feature B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has B.", done = 40 } } } },
]
"#;

const CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a.txt", content = "A, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature B" }
repeat = true
steps = [
  { write = "b.txt", content = "B, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished B." } } },
]
"#;

fn script() -> String {
    format!("{HEAD}{REVIEW}{DELEGATE}{CODER}")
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

fn leases_of(s: &ProjectState, agent: AgentId) -> Vec<&x100_core::fold::LeaseRecord> {
    s.agent(agent)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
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
        .is_some_and(|t| matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)))
}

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
            (on.worker, on.task),
            (c.worker, c.task),
            "commit {} for {:?} is on {}",
            c.hash.0,
            c.task,
            on.name
        );
    }
    assert_eq!(merges.len(), 2, "one landing for each task: {merges:?}");
    let file = |t: TaskId| if t == a { "a.txt" } else { "b.txt" };
    for (task, merge) in merges {
        let parents = git(&dir, &["rev-list", "--parents", "-n", "1", &merge.0]);
        assert_eq!(
            parents.split(' ').count(),
            2,
            "one squash commit for {task}"
        );
        let changed = git(&dir, &["show", "--name-only", "--format=", &merge.0]);
        assert_eq!(
            changed,
            file(*task),
            "the landing of {task} ({}) carries its own file alone",
            merge.0
        );
    }
    let (first, second) = (&merges[0], &merges[1]);
    let listed = git(&dir, &["ls-tree", "--name-only", &first.1.0]);
    assert!(listed.lines().any(|f| f == file(first.0)), "{listed}");
    assert!(
        !listed.lines().any(|f| f == file(second.0)),
        "the first merge, of {}, has the other task's file: {listed}",
        first.0
    );
    assert!(
        is_in(&dir, &first.1.0, &second.1.0),
        "both land on main, one on the other"
    );
}

async fn two_tasks_in_turn() -> (World, AgentId, Vec<(TaskId, CommitId)>) {
    let script = script();
    let w = World::new(Setup::new(&script)).await;
    w.send("Ship two features").await;
    w.until("both features have landed on main", |s| {
        done(s, "Feature A") && done(s, "Feature B")
    })
    .await;
    let coder = w.agent("Coder");
    let merges = coder_merges(&w, coder);
    each_merge_carries_its_own_task(&w, coder, &merges);
    let git = x100_store::Git::new(w.project_dir());
    assert!(!git.worktree_path(coder).exists());
    (w, coder, merges)
}

async fn removed(path: &Path) -> bool {
    let since = std::time::Instant::now();
    while path.exists() {
        if since.elapsed() > WAIT {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    true
}

async fn worked_and_merged(
    w: &World,
    coder: AgentId,
    merges: &[(TaskId, CommitId)],
    order: [&str; 2],
) {
    let s = w.state();
    let worked: Vec<TaskId> = order.iter().map(|t| task_titled(&s, t).unwrap()).collect();
    let leases = leases_of(&s, coder);
    assert_eq!(
        leases.iter().map(|d| d.run.task).collect::<Vec<_>>(),
        worked.iter().map(|t| Some(*t)).collect::<Vec<_>>(),
        "a connection for each task, in turn"
    );
    assert!(leases[0].ended.is_some_and(|e| e <= leases[1].started));
    assert_eq!(
        merges.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        [worked[0], worked[1]],
        "each task merges once accepted, in the order worked"
    );
    assert!(
        removed(&task_worktree(&w.project_dir(), &s, coder, worked[0])).await,
        "the first task's worktree is removed"
    );
    let first = s.task_run(coder, worked[0]).unwrap().run.id;
    let git = x100_store::Git::new(w.project_dir());
    assert!(
        git.resolve(&format!("x100/{coder}-{first}")).is_ok(),
        "the first task's branch stays"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reused_worker_does_two_tasks_in_turn_and_each_accept_merges_only_its_own() {
    let (w, coder, merges) = two_tasks_in_turn().await;
    worked_and_merged(&w, coder, &merges, ["Feature A", "Feature B"]).await;
    w.finish().await;
}

const RESTART_CODER: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "It took a restart." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "A is in.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "You take over", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a2.txt", content = "A, after the restart\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A. It took a restart." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "a.txt", content = "A, before the restart\n" },
  { run = "sleep 600" },
]

"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_mid_task_a_worker_finishes_it_on_its_branch() {
    let script = format!("{HEAD}{RESTART_CODER}{DELEGATE}");
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Ship two features").await;
    let wrote = |s: &ProjectState| {
        let (Some(a), Some(coder)) = (
            task_titled(s, "Feature A"),
            s.agents().find(|x| x.name == "Coder").map(|x| x.id),
        ) else {
            return false;
        };
        let dir = s.project().unwrap().code_dir.clone().unwrap();
        task_worktree(&dir, s, coder, a).join("a.txt").exists()
    };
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
    w.until("Tech accepts A", |s| {
        task_titled(s, "Feature A")
            .and_then(|t| s.task(t))
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let a = task_titled(&s, "Feature A").unwrap();
    let leases = leases_of(&s, coder);
    assert_eq!(
        leases.iter().map(|d| d.run.task).collect::<Vec<_>>(),
        [Some(a), Some(a)],
        "A, and A again after the restart"
    );
    assert!(matches!(
        &leases[1].grant.why,
        x100_core::run::LeaseStart::Handoff(h) if h.replaces == leases[0].lease
    ));
    let a_run = s.task_run(coder, a).unwrap().run.id;
    let a_head = format!("x100/{coder}-{a_run}");
    let dir = w.project_dir();
    let listed = git(&dir, &["ls-tree", "--name-only", &a_head]);
    assert!(listed.lines().any(|f| f == "a.txt"), "{listed}");
    assert!(listed.lines().any(|f| f == "a2.txt"), "{listed}");
    let given = w.store.threads.read_agent(coder, None, 1_000).unwrap();
    assert!(
        given.iter().any(|(_, e)| matches!(&e.body,
            ItemBody::Input { text, .. } if text.contains("Every process it had started stopped with it"))),
        "Coder, cut off with its command running, is told its processes stopped"
    );
    w.finish().await;
}

const OLD_LAYOUT: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "Ship two features" }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Coder has A.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Ship two features" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build feature A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { run = "sleep 600" },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
repeat = true
steps = [
  { write = "a.txt", content = "A, by Coder\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
        !task_worktree(&dir, &s, coder, a).exists(),
        "Coder has not started on A"
    );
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
    let run = s.task_run(coder, a).unwrap().run.id;
    let branch = format!("x100/{coder}-{run}");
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
