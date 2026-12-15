mod common;

use common::{Env, create_project, until};
use serde_json::{Value, json};
use x100_client::roadmap::{Folding, Roadmap, Thread};
use x100_core::comment::Target;
use x100_core::message::Route;
use x100_core::task::TaskState;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lead_discards_a_planned_branch_and_keeps_its_history() {
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        include_str!("scripts/discard_planned.toml"),
    )
    .unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "roadmap").await;
    client
        .send_chat(project, "Prepare the roadmap", vec![], None)
        .await
        .unwrap();

    let (question, before) = until(
        &client,
        project,
        "the project lead lists the planned tasks",
        |p| {
            p.messages()
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .find_map(|m| {
                    m.message
                        .body
                        .strip_prefix("May I proceed with discarding the planned tasks? ")
                        .map(|body| (m.message.id, body.to_owned()))
                })
        },
    )
    .await;
    let before: Value = serde_json::from_str(&before).unwrap();
    let tasks = before["matches"].as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    let id = |i: usize| tasks[i]["task"].as_str().unwrap().parse().unwrap();
    let [obsolete, follow_up, keep] = [id(0), id(1), id(2)];
    assert_eq!(tasks[0]["title"], "Obsolete decision");
    assert_eq!(tasks[1]["parent"], json!(obsolete));
    assert_eq!(tasks[2]["title"], "Publish the plan");

    client
        .send_chat(
            project,
            format!("Discard the obsolete plan\nObsolete task: {obsolete}"),
            vec![],
            Some(question),
        )
        .await
        .unwrap();
    let (state, after, history) = until(
        &client,
        project,
        "the project lead records the discard",
        |p| {
            let note = |prefix| {
                p.messages()
                    .filter(|m| m.message.route == Route::LeadToBuilder)
                    .flat_map(|m| m.message.body.lines())
                    .find_map(|line| line.strip_prefix(prefix).map(str::to_owned))
            };
            Some((
                p.clone(),
                note("After discard: ")?,
                note("Discard history: ")?,
            ))
        },
    )
    .await;
    let after: Value = serde_json::from_str(&after).unwrap();
    assert_eq!(after["matches"], json!([tasks[2]]));
    let history: x100_core::thread_search::SearchResult = serde_json::from_str(&history).unwrap();
    let passages = &history.passages;
    for task in [obsolete, follow_up] {
        let rec = state.task(task).unwrap();
        assert_eq!(rec.state, TaskState::Cancelled(None, None));
        assert_eq!(
            rec.discarded.as_deref(),
            Some("The owner already answered.")
        );
        let thread = Thread::read(&state, Target::Task(task)).unwrap();
        assert!(thread.about.contains("Cancelled"));
        assert!(thread.about.contains("The owner already answered."));
        assert!(
            passages.iter().any(|p| p.reference.task == Some(task) && p.quote == "The owner already answered."),
            "{passages:?}"
        );
    }
    let parent = state.task(obsolete).unwrap().task.parent.unwrap();
    assert_eq!(state.rollup(parent).unwrap().below, 1);
    let roadmap = Roadmap::read(&state, &Folding::everything());
    assert!(
        roadmap
            .rows
            .iter()
            .all(|r| r.id != obsolete && r.id != follow_up)
    );
    let row = roadmap.rows.iter().find(|r| r.id == keep).unwrap();
    assert_eq!(json!(row.code()), tasks[2]["number"]);
    until(
        &client,
        project,
        "the project lead waits after cleanup",
        |p| {
            p.task(parent)
                .filter(|t| {
                    t.progress
                        .as_ref()
                        .is_some_and(|n| n.note == "The cleanup is recorded.")
                })
                .map(|_| ())
        },
    )
    .await;
    daemon.terminate();
}
