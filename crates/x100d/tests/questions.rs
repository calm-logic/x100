mod common;
use common::*;
use x100_client::questions::{cards, prepare};
use x100_client::{Client, ClientError};
use x100_core::fold::{ChatItem, ProjectState};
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

type Sent = (MessageId, Option<MessageId>, String);

fn builder_messages(p: &ProjectState) -> Vec<Sent> {
    p.chat()
        .iter()
        .filter_map(|c| match c.item {
            ChatItem::Message(id) => p.message(id),
            ChatItem::Report { .. } => None,
        })
        .map(|m| &m.message)
        .filter(|m| m.route == Route::BuilderToLead)
        .map(|m| (m.id, m.in_reply_to, m.body.clone()))
        .collect()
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

    let mut sent = builder_messages(&clients[0].project(project).unwrap());
    assert_eq!(sent.len(), 1, "{sent:?}");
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
                let sent = client
                    .send_chat(project, body.clone(), vec![], question)
                    .await;
                (sent, body)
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
        sent.push((id, Some(card.id), body));
        for client in &clients {
            let p = quiet_with(client, project, 2 - i).await;
            assert_eq!(builder_messages(&p), sent);
            assert_eq!(cards(&p), asked[i + 1..]);
        }
    }

    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    let p = quiet_with(&client, project, 1).await;
    assert_eq!(cards(&p), asked[2..]);
    assert_eq!(builder_messages(&p), sent);
    for card in &asked[..2] {
        refused_as_answered(
            client
                .send_chat(project, "Too late", vec![], Some(card.id))
                .await,
        );
    }

    let plain = p
        .messages()
        .find(|m| {
            m.message.route == Route::LeadToBuilder
                && m.message.written.is_some()
                && m.message.question.is_none()
        })
        .expect("an ordinary Lead message remains replyable after restart")
        .message
        .id;
    for target in [Some(plain), Some(plain), Some(sent[1].0), None] {
        let id = client
            .send_chat(project, "Thanks", vec![], target)
            .await
            .expect("a message that answers no question is always taken");
        sent.push((id, target, "Thanks".into()));
    }
    let p = until(&client, project, "the four messages", |p| {
        (builder_messages(p).len() >= sent.len() && !working(p)).then(|| p.clone())
    })
    .await;
    assert_eq!(builder_messages(&p), sent);
    assert_eq!(cards(&p), asked[2..]);
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_conversations_keep_their_own_questions_across_restart() {
    use x100_core::message::ChatTarget::{New, Primary, Thread};
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), r#"
[harness]
name = "fake-project-chats"
[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }
[[turn]]
when = { input_contains = "Blue" }
steps = [{ request = true }, { text = "Recorded." }]
[[turn]]
when = { input_contains = "Plan delivery" }
steps = [{call = { ask = { text = "When should it ship?", header = "Shipping", options = [{label = "Today", description = "Now"}, {label = "Later", description = "Tomorrow"}] } }}]
[[turn]]
when = { input_contains = "Plan colour" }
steps = [{call = { ask = { text = "Which colour?", header = "Colour", options = [{label = "Red", description = "Warm"}, {label = "Blue", description = "Cool"}] } }}]
[[turn]]
repeat = true
steps = [{ request = true }, { text = "Recorded." }]
"#).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "plans").await;
    client
        .send_chat(project, "Plan delivery", vec![], None)
        .await
        .unwrap();
    let root = client
        .send_chat_in(project, "Plan colour", vec![], None, None, New)
        .await
        .unwrap();
    let original = until(&client, project, "two open questions", |p| {
        (cards(p).len() == 2 && !working(p)).then(|| cards(p))
    })
    .await;
    assert_eq!(original[0].header, "Shipping");
    assert_eq!(original[1].header, "Colour");
    client
        .request(x100_proto::EditConversation {
            project,
            target: Thread(root),
            edit: x100_core::message::ConversationEdit::Rename("Garden colour".into()),
        })
        .await
        .unwrap();
    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    until(&client, project, "both questions restored", |p| {
        (cards(p) == original).then_some(())
    })
    .await;
    let state = client.state();
    let p = &state.projects[&project];
    assert_eq!(
        p.conversations()
            .iter()
            .map(|c| (c.target, c.title.as_str()))
            .collect::<Vec<_>>(),
        [(Primary, "Plan delivery"), (Thread(root), "Garden colour")]
    );
    for (target, card) in [(Primary, &original[0]), (Thread(root), &original[1])] {
        let items = x100_client::stack::items_in(p, &state.daemon, target);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].question(), Some(card));
    }
    assert!(x100_client::stack::items_in(p, &state.daemon, New).is_empty());
    let question = Some(original[1].id);
    assert!(
        matches!(client.send_chat_in(project,"Blue",vec![],question,None,Primary).await, Err(ClientError::Rpc(e)) if e.message.contains("another conversation"))
    );
    let answer = client
        .send_chat(project, "Blue", vec![], question)
        .await
        .unwrap();
    until(
        &client,
        project,
        "the colour answer stays in its conversation",
        |p| {
            (p.message_target(answer) == Thread(root)
                && cards(p) == original[..1]
                && p.messages()
                    .any(|m| m.message.body == "Recorded." && m.message.thread == Some(root)))
            .then_some(())
        },
    )
    .await;
    daemon.terminate();
}
