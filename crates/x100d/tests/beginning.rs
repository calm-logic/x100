//! The daemon creates a ready project before chat and preserves its conversation on restart.

mod common;

use common::*;
use x100_core::agent::AgentState;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::message::Route;
use x100_proto::ListProjects;

/// The builder's messages and the CEO's answers, in the order they were written: the chat's. The
/// messages by id are not in it, since ids made in the same millisecond do not sort by time, so
/// an answer can come before what it answers.
fn conversation(p: &ProjectState) -> Vec<(Route, String)> {
    p.chat()
        .iter()
        .filter_map(|c| match c.item {
            ChatItem::Message(id) => p.message(id),
            _ => None,
        })
        .map(|m| (m.message.route, m.message.body.clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_project_is_ready_before_chat_and_its_conversation_survives_restart() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    assert!(client.with_state(|s| s.projects.is_empty()));

    let project = client
        .create_project(x100_proto::ProjectSource::New {
            name: "Project".into(),
        })
        .await
        .unwrap();
    let ready = client
        .request(x100_proto::GetProject { project })
        .await
        .unwrap();
    assert_eq!(ready.drivers().count(), 0);
    let folder = env.projects_root().join("project");
    assert_eq!(ready.project().unwrap().code_dir.as_ref(), Some(&folder));
    client
        .send_chat(project, "hello there", vec![], None)
        .await
        .unwrap();
    // The client was following before the project existed, and its events reached it.
    let s = until(
        &client,
        project,
        "the follower sees the CEO's answer, its turn over",
        |p| {
            let ceo = p.project()?.ceo;
            let answered = p.messages().any(|m| m.message.route == Route::CeoToBuilder);
            (answered && !working(p) && p.agent(ceo)?.state == AgentState::Idle).then(|| p.clone())
        },
    )
    .await;
    let p = s.project().unwrap();
    assert_eq!((p.name(), p.code_dir.as_ref()), ("Project", Some(&folder)));
    assert_eq!(s.tasks().count(), 0);
    let before = conversation(&s);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0], (Route::BuilderToCeo, "hello there".to_owned()));
    let listed = client.request(ListProjects {}).await.unwrap().projects;
    assert_eq!(
        (
            listed.len(),
            listed[0].name.as_ref(),
            listed[0].dir.as_ref()
        ),
        (
            1,
            Some(&"Project".to_owned()),
            Some(&folder.display().to_string())
        )
    );

    // Its state is in the daemon's data directory under its id, and its Git repository is under the projects root.
    assert!(
        x100_store::project_dir(&env.data, project)
            .join("store.sqlite")
            .exists()
    );
    assert!(folder.join(".git").is_dir());

    daemon.terminate();
    drop(client);
    let mut daemon = env.spawn();
    let client = env.client().await;
    let s = until(&client, project, "the project is back", |p| Some(p.clone())).await;
    assert_eq!(conversation(&s), before, "the conversation is kept");
    assert_eq!(s.project().unwrap().name(), "Project");

    // And it carries on: a further message is answered.
    client
        .send_chat(project, "still there?", vec![], None)
        .await
        .unwrap();
    until(&client, project, "the CEO answers after the restart", |p| {
        (p.messages()
            .filter(|m| m.message.route == Route::CeoToBuilder)
            .count()
            == 2)
            .then_some(())
    })
    .await;
    daemon.terminate();
}
