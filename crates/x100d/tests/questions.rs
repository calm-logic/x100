mod common;
use common::*;
use x100_core::message::Route;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn decision_cards_and_their_options_survive_restart_and_only_the_answered_card_closes() {
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        include_str!("../../x100-orch/tests/scripts-single/questions.toml"),
    )
    .unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "cards").await;
    client
        .send_chat(project, "Ask me three things", vec![], None)
        .await
        .unwrap();
    let original = until(
        &client,
        project,
        "three cards and the project lead waiting",
        |p| {
            let cards = x100_client::questions::cards(p);
            (cards.len() == 3 && !working(p)).then_some(cards)
        },
    )
    .await;
    assert!(
        original
            .iter()
            .all(|c| c.options.len() == 2 && c.options[0].recommended)
    );
    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    until(&client, project, "the cards after restart", |p| {
        (x100_client::questions::cards(p) == original).then_some(())
    })
    .await;
    client
        .send_chat(
            project,
            original[0].answer(Some(2), "").unwrap(),
            vec![],
            Some(original[0].id),
        )
        .await
        .unwrap();
    until(&client, project, "only the answered card closes", |p| {
        let cards = x100_client::questions::cards(p);
        (cards == original[1..]).then_some(())
    })
    .await;
    let p = client.project(project).unwrap();
    let answer = p
        .messages()
        .find(|m| {
            m.message.route == Route::BuilderToLead && m.message.in_reply_to == Some(original[0].id)
        })
        .unwrap();
    assert_eq!(answer.message.body, "Later");
    until(
        &client,
        project,
        "the project lead receives its answer",
        |p| {
            p.messages()
                .any(|m| {
                    m.message.route == Route::LeadToBuilder
                        && m.message
                            .body
                            .starts_with("Received A message from the builder")
                        && m.message.body.contains("Later")
                })
                .then_some(())
        },
    )
    .await;
    daemon.terminate();
}
