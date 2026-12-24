mod common;
use common::*;
use x100_core::project::SettingChange;
use x100_core::review::AgentsReview;
use x100_core::run::RunPurpose;
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-agents-review"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nLanded: " }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make the page" }
steps = [
  { call = { task = { raise = { title = "One page", ask = "One page.", attachments = [], specs = [] } } }, save = "requested" },
  { call = { delegate = { name = "Page", task = { new = { title = "Write the page", ask = "Write it.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "The page is out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Page\n", input_contains = "A task for you: Write the page" }
steps = [
  { write = "page.txt", content = "page\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The page is in." } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "One picture, with nothing over anything else." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_work_is_reviewed_once_and_reads_the_same_after_a_restart() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "page").await;
    let p = caught_up(&client, project).await;
    assert_eq!(p.agents_review(), AgentsReview::FinishedWork);
    for change in [
        SettingChange::MergeReview(Some(false)),
        SettingChange::Specs(false),
        SettingChange::ReflectAfterAccepted(false),
    ] {
        client.change_setting(project, change).await.unwrap();
    }
    client
        .send_chat(project, "Make the page", vec![], None)
        .await
        .unwrap();
    until(&client, project, "the page is done", |p| {
        p.tasks()
            .find(|t| t.task.parent.is_none() && p.reflection_of(t.task.id).is_none())
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
            .then_some(())
    })
    .await;
    drop(client);
    daemon.terminate();

    let mut daemon = env.spawn();
    let client = env.client().await;
    let p = caught_up(&client, project).await;
    assert_eq!(p.agents_review(), AgentsReview::FinishedWork);
    let reviewed: Vec<_> = p
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Review)
        .filter_map(|r| p.task(r.run.task?))
        .map(|t| t.task.parent)
        .collect();
    assert_eq!(reviewed, [None], "only the builder's task was reviewed");
    daemon.terminate();
}
