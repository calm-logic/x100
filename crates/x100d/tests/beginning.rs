mod common;

use common::*;
use x100_core::agent::AgentState;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::message::Route;
use x100_proto::ListProjects;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    assert_eq!(ready.leases().count(), 0);
    let folder = env.projects_root().join("project");
    assert_eq!(ready.project().unwrap().code_dir.as_ref(), Some(&folder));
    client
        .send_chat(project, "hello there", vec![], None)
        .await
        .unwrap();
    let s = until(
        &client,
        project,
        "the follower sees the project lead's answer, its turn over",
        |p| {
            let lead = p.project()?.lead;
            let answered = p
                .messages()
                .any(|m| m.message.route == Route::LeadToBuilder);
            (answered && !working(p) && p.agent(lead)?.state == AgentState::Idle).then(|| p.clone())
        },
    )
    .await;
    let p = s.project().unwrap();
    assert_eq!((p.name(), p.code_dir.as_ref()), ("Project", Some(&folder)));
    assert_eq!(s.tasks().count(), 0);
    let before = conversation(&s);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0], (Route::BuilderToLead, "hello there".to_owned()));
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

    client
        .send_chat(project, "still there?", vec![], None)
        .await
        .unwrap();
    until(
        &client,
        project,
        "the project lead answers after the restart",
        |p| {
            (p.messages()
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .count()
                == 2)
                .then_some(())
        },
    )
    .await;
    daemon.terminate();
}
