mod common;

use std::path::PathBuf;

use common::{Env, create_project, review_every_part, until};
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
  { call = { task = { raise = { title = "Ship A and B", ask = "Ship A and B.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "setup" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Two features", ask = "A and B.", attachments = [] } }, effort = "low" } }, save = "both" },
  { text = "On it." },
  { call = { wait = { task = "{{setup.task}}", progress = { note = "With Tech.", done = 20 } } } },
]

# Tech gives Coder A, then accepts A and reuses Coder's run for B, and waits for B.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Two features" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Feature A", ask = "Build A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has A.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Coder finished A." }
steps = [
  { call = { delegate = { reuse = "{{a.run}}", task = { new = { title = "Feature B", ask = "Build B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has B.", done = 35 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for B.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature A" }
steps = [
  { write = "a.txt", content = "A, by Coder" },
  { sleep_ms = 1500 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Coder finished A." } } },
]

# B looks beside its worktree, where another of Coder's is on the machine.
[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Feature B" }
steps = [
  { run = "ls -a .. > peeked.txt 2>&1; cat ../*/other.txt >> peeked.txt 2>&1; true" },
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandbox_for_one_task_shows_nothing_of_the_workers_other_tasks_worktree() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "two").await;
    review_every_part(&client, project).await;
    client
        .send_chat(project, "TWO FEATURES", vec![], None)
        .await
        .unwrap();
    let coder: AgentId = until(&client, project, "Coder works on A", |p| {
        p.agents().find(|x| x.name == "Coder").map(|x| x.id)
    })
    .await;
    let git = x100_store::Git::new(PathBuf::from(env.project_dir("two")));
    let other = git.run_worktree_path(coder, x100_core::id::RunId::from_u128(0xa));
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("other.txt"), "Coder's other task").unwrap();
    let b = until(&client, project, "Coder reports B", |p| {
        reported(p, "Feature B")
    })
    .await;
    let s = client.project(project).unwrap();
    let a = reported(&s, "Feature A").expect("Coder reported A first");
    let in_b = git.run_worktree_path(coder, s.task_run(coder, b).unwrap().run.id);
    assert_eq!(
        std::fs::read_to_string(other.join("other.txt")).unwrap(),
        "Coder's other task",
        "Coder's other worktree is there on the machine"
    );
    let peeked = std::fs::read_to_string(in_b.join("peeked.txt")).unwrap();
    assert!(!peeked.contains("Coder's other task"), "{peeked}");
    let other_name = other.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        !peeked.contains(&other_name),
        "B's sandbox lists Coder's other worktree: {peeked}"
    );
    let tasks: Vec<Option<TaskId>> = s
        .agent(coder)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .map(|d| d.run.task)
        .collect();
    assert_eq!(tasks, [Some(a), Some(b)]);
}
