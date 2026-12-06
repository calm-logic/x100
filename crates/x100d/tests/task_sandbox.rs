//! Through the daemon as a child process, on the fake harness, in real sandboxes: a worker that runs
//! one task at a time works on each in a sandbox over that task's worktree alone. Coder does
//! Feature A, then Feature B; B's sandbox, looking beside its worktree for A's, finds nothing of it,
//! while A's worktree is still there on the machine.

mod common;

use std::path::PathBuf;

use common::{Env, create_project, until};
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "TWO FEATURES" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nTwo features." } } },
  { call = { raise_task = { title = "Ship A and B", ask = "Ship A and B.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "setup" },
  { call = { start_task = { task = "{{setup.task}}" } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Two features", ask = "A and B.", attachments = [] } }, effort = "low" } }, save = "both" },
  { call = { wait = { task = "{{setup.task}}", progress = { note = "With Tech.", done = 20 } } } },
]

# Tech gives Coder, which runs one task at a time, both features, and waits for B.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Two features" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes features, one at a time." } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has A and B.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for B.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "a.txt", content = "A, by Coder" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]

# B looks beside its worktree, where A's is on the machine.
[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Feature B" }
steps = [
  { run = "ls -a .. > peeked.txt 2>&1; cat ../*/a.txt >> peeked.txt 2>&1; true" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished B." } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn reported(p: &x100_core::fold::ProjectState, title: &str) -> Option<TaskId> {
    p.tasks()
        .find(|t| t.task.title == title)
        .filter(|t| matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)))
        .map(|t| t.task.id)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sandbox_for_one_task_shows_nothing_of_the_workers_other_tasks_worktree() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "two").await;
    client
        .send_chat(project, "TWO FEATURES", vec![], None)
        .await
        .unwrap();
    let b = until(&client, project, "Coder reports B", |p| {
        reported(p, "Feature B")
    })
    .await;
    let s = client.project(project).unwrap();
    let a = reported(&s, "Feature A").expect("Coder reported A first");
    let coder: AgentId = s.agents().find(|x| x.role == "Coder").unwrap().id;
    let git = x100_store::Git::new(PathBuf::from(env.project_dir("two")));
    let (in_a, in_b) = (
        git.task_worktree_path(coder, a),
        git.task_worktree_path(coder, b),
    );
    assert_eq!(
        std::fs::read_to_string(in_a.join("a.txt")).unwrap(),
        "A, by Coder",
        "A's worktree is there on the machine"
    );
    let peeked = std::fs::read_to_string(in_b.join("peeked.txt")).unwrap();
    assert!(!peeked.contains("A, by Coder"), "{peeked}");
    let a_name = in_a.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        !peeked.contains(&a_name),
        "B's sandbox lists A's worktree: {peeked}"
    );
    // Each driver ran in a sandbox of its own task.
    let tasks: Vec<Option<TaskId>> = s
        .agent(coder)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d))
        .map(|d| d.driver.task)
        .collect();
    assert_eq!(tasks, [Some(a), Some(b)]);
}
