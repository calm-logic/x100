mod common;
use common::*;
use x100_client::questions::{cards, prepare};
use x100_client::{Client, ClientError};
use x100_core::fold::ProjectState;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_proto::ErrorCode;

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
            let cards = cards(p);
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
        (cards(p) == original).then_some(())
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
        let cards = cards(p);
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

fn refused_as_answered(sent: Result<MessageId, ClientError>) {
    match sent {
        Err(ClientError::Rpc(e)) if e.code == ErrorCode::WrongState => {
            assert!(e.message.contains("already been answered"), "{e}");
        }
        other => panic!("a late answer was not refused as one: {other:?}"),
    }
}

fn answers_to(p: &ProjectState, question: MessageId) -> Vec<(MessageId, String)> {
    p.messages()
        .filter(|m| {
            m.message.route == Route::BuilderToLead && m.message.in_reply_to == Some(question)
        })
        .map(|m| (m.message.id, m.message.body.clone()))
        .collect()
}

fn builder_messages(p: &ProjectState) -> usize {
    p.messages()
        .filter(|m| m.message.route == Route::BuilderToLead)
        .count()
}

async fn quiet_with(client: &Client, project: ProjectId, open: usize) -> ProjectState {
    until(client, project, "the project lead waiting", |p| {
        (cards(p).len() == open && !working(p)).then(|| p.clone())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_clients_answering_one_question_leave_one_answer_and_the_other_is_refused() {
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        include_str!("../../x100-orch/tests/scripts-single/questions.toml"),
    )
    .unwrap();
    let mut daemon = env.spawn();
    let clients = [env.client().await, env.client().await];
    let project = create_project(&clients[0], &env, "race").await;
    clients[0]
        .send_chat(project, "Ask me three things", vec![], None)
        .await
        .unwrap();
    let asked = cards(&quiet_with(&clients[0], project, 3).await);
    assert_eq!(cards(&quiet_with(&clients[1], project, 3).await), asked);

    let mut won = Vec::new();
    for (i, card) in asked[..2].iter().enumerate() {
        let shown = clients[0].project(project).unwrap();
        let drafts = [(Some(2), ""), (None, "Tomorrow")].map(|(choice, text)| {
            let (reply, body) = prepare(&shown, Some(card.id), choice, text, false).unwrap();
            assert_eq!(reply, Some(card.id));
            body
        });
        assert_eq!(drafts, ["Later", "free-form: Tomorrow"]);
        let mut sends = tokio::task::JoinSet::new();
        for n in 0..8 {
            let (client, body) = (clients[n % 2].clone(), drafts[(n / 2 + i) % 2].clone());
            let question = Some(card.id);
            sends.spawn(async move {
                let sent = client.send_chat(project, body.clone(), vec![], question);
                (sent.await, body)
            });
        }
        let (mut taken, refused): (Vec<_>, Vec<_>) = sends
            .join_all()
            .await
            .into_iter()
            .partition(|(sent, _)| sent.is_ok());
        assert_eq!((taken.len(), refused.len()), (1, 7), "{taken:?}");
        for (sent, _) in refused {
            refused_as_answered(sent);
        }
        let Some((Ok(id), body)) = taken.pop() else {
            panic!("no answer was taken");
        };
        let answer = (id, body);
        for client in &clients {
            let p = quiet_with(client, project, 2 - i).await;
            assert_eq!(answers_to(&p, card.id), std::slice::from_ref(&answer));
            assert_eq!(cards(&p), asked[i + 1..]);
        }
        won.push(answer);
    }

    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    let p = quiet_with(&client, project, 1).await;
    assert_eq!(cards(&p), asked[2..]);
    for (card, answer) in asked.iter().zip(&won) {
        assert_eq!(answers_to(&p, card.id), std::slice::from_ref(answer));
        refused_as_answered(
            client
                .send_chat(project, "Too late", vec![], Some(card.id))
                .await,
        );
    }

    let plain = p
        .messages()
        .find(|m| m.message.body == "The header is in.")
        .unwrap()
        .message
        .id;
    let before = builder_messages(&p);
    for target in [Some(plain), Some(plain), Some(won[0].0), None] {
        client
            .send_chat(project, "Thanks", vec![], target)
            .await
            .expect("a message that answers no question is always taken");
    }
    let p = until(&client, project, "the four messages", |p| {
        (builder_messages(p) == before + 4).then(|| p.clone())
    })
    .await;
    assert_eq!(cards(&p), asked[2..]);
    assert!(p.messages().all(|m| m.message.body != "Too late"));
    daemon.terminate();
}
