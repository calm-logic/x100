mod common;
use common::*;
use x100_core::message::Route;
use x100_proto::CreateProject;

use gpui::VisualTestContext;
use x100_client::Client;
use x100_client::questions::Card;
use x100_core::id::{MessageId, ProjectId};

const SCRIPT: &str = include_str!("../../x100-orch/tests/scripts-single/questions.toml");

fn three_cards() -> (Run, Client, ProjectId, Vec<Card>) {
    let run = Run::scripted(SCRIPT);
    let client = run.client();
    let (project, cards) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .unwrap()
            .project;
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ask me three things", vec![], None)
            .await
            .unwrap();
        let cards = until(&client, project, "three decision cards", |p| {
            let cards = questions_in_stack_order(p);
            (cards.len() == 3).then_some(cards)
        })
        .await;
        (project, cards)
    });
    (run, client, project, cards)
}

fn open_chat(run: &mut Run, client: &Client) -> VisualTestContext {
    let (_, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first option is visible", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });
    vcx
}

fn type_text(vcx: &mut VisualTestContext, text: &str) {
    click(vcx, "composer-input");
    vcx.simulate_input(text);
    pump(vcx);
}

#[track_caller]
fn says(vcx: &mut VisualTestContext, words: &str) {
    let selector = leak(format!("composer-target: {words}"));
    assert!(bounds(vcx, selector).is_some(), "the box says {words:?}");
}

fn reply_to(
    vcx: &mut VisualTestContext,
    client: &Client,
    project: ProjectId,
    body: &str,
) -> Option<MessageId> {
    pump_for(vcx, client, ("the message is stored", WAIT), |s| {
        s.projects
            .get(&project)?
            .messages()
            .find(|m| m.message.route == Route::BuilderToLead && m.message.body == body)
            .map(|m| m.message.in_reply_to)
    })
}

fn open_cards(client: &Client, project: ProjectId) -> Vec<MessageId> {
    let p = client.project(project).unwrap();
    questions_in_stack_order(&p).iter().map(|c| c.id).collect()
}

fn answer_button(vcx: &mut VisualTestContext, question: MessageId) {
    let button = leak(format!("answer-{question}"));
    let list = bounds(vcx, "thread-list-chat").expect("the thread");
    vcx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5_000.))),
        ..Default::default()
    });
    pump(vcx);
    pump_until_drawn_scrolling_up(vcx, "thread-list-chat", button);
    click(vcx, button);
}

#[test]
fn a_typed_answer_is_linked_folded_or_not_by_enter_or_by_send_and_its_card_leaves() {
    let (mut run, client, project, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);

    type_text(&mut vcx, "First, today");
    says(&mut vcx, "Answering 1 of 3 above");
    icon_with_tip(&mut vcx, "send", "Send the answer");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: First, today"),
        Some(cards[0].id)
    );
    let second = leak(format!("dock-item-{}", cards[1].id));
    pump_until(&mut vcx, "the next card shows", |vcx| {
        bounds(vcx, second).is_some()
    });
    assert_eq!(open_cards(&client, project), [cards[1].id, cards[2].id]);

    click(&mut vcx, "dock-fold");
    type_text(&mut vcx, "It is on");
    says(&mut vcx, &format!("Answering 1 of 2: {}", cards[1].body));
    click(&mut vcx, "send");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: It is on"),
        Some(cards[1].id)
    );
    let third = leak(format!("dock-item-{}", cards[2].id));
    pump_until(&mut vcx, "the last card shows", |vcx| {
        bounds(vcx, third).is_some()
    });
    assert_eq!(open_cards(&client, project), [cards[2].id]);

    drop(vcx);
    let mut again = open_chat(&mut run, &client);
    assert!(
        bounds(&mut again, third).is_some(),
        "a new window shows only what is open"
    );
    says(&mut again, "Answering the card above");
}

#[test]
fn a_separate_message_is_chosen_for_one_draft_and_answer_takes_it_back() {
    let (mut run, client, project, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);

    type_text(&mut vcx, "By the way");
    click(&mut vcx, "send-apart");
    says(&mut vcx, "Separate message, not an answer");
    icon_with_tip(&mut vcx, "send", "Send");
    click(&mut vcx, "send");
    assert_eq!(reply_to(&mut vcx, &client, project, "By the way"), None);
    assert_eq!(
        open_cards(&client, project).len(),
        3,
        "nothing was answered"
    );

    type_text(&mut vcx, "Ready now");
    says(&mut vcx, "Answering 1 of 3 above");
    click(&mut vcx, "send-apart");
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering 1 of 3 above");

    click(&mut vcx, "send-apart");
    click(&mut vcx, "dock-fold");
    answer_button(&mut vcx, cards[0].id);
    says(&mut vcx, "Answering 1 of 3 above");
    assert!(
        bounds(&mut vcx, "question-option-1").is_some(),
        "Answer opens the folded card it names"
    );

    click(&mut vcx, "send-apart");
    answer_button(&mut vcx, cards[2].id);
    says(&mut vcx, "Answering 3 of 3 above");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Ready now"),
        Some(cards[2].id)
    );
    assert_eq!(open_cards(&client, project), [cards[0].id, cards[1].id]);
}

#[test]
fn a_draft_whose_question_closes_is_kept_and_goes_nowhere_until_the_builder_says() {
    let (mut run, client, project, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);
    type_text(&mut vcx, "Mine");
    run.rt
        .block_on(client.send_chat(project, "Elsewhere", vec![], Some(cards[0].id)))
        .unwrap();
    let second = leak(format!("dock-item-{}", cards[1].id));
    pump_until(&mut vcx, "the stack moves to the next card", |vcx| {
        bounds(vcx, second).is_some()
    });
    says(&mut vcx, "The question this answers is closed");
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "composer-error").is_some());
    assert!(
        !client
            .project(project)
            .unwrap()
            .messages()
            .any(|m| m.message.body.contains("Mine")),
        "it is neither sent apart nor to the next question"
    );
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering 1 of 2 above");
    assert!(bounds(&mut vcx, "composer-error").is_none());
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Mine"),
        Some(cards[1].id)
    );
}

#[test]
fn an_answer_that_fails_to_send_keeps_its_draft_its_card_and_its_question() {
    let (mut run, client, project, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);
    type_text(&mut vcx, "Tomorrow");
    run.daemon.stop();
    vcx.simulate_keystrokes("enter");
    pump_until(&mut vcx, "the failure is said", |vcx| {
        bounds(vcx, "composer-error").is_some()
    });
    says(&mut vcx, "Answering 1 of 3 above");
    assert!(bounds(&mut vcx, "question-option-1").is_some());
    run.daemon.restart(START);
    let composer = bounds(&mut vcx, "composer-input").unwrap();
    pump_until(
        &mut vcx,
        "the answer is sent once the daemon is back",
        |vcx| {
            vcx.simulate_click(composer.center(), gpui::Modifiers::none());
            vcx.simulate_keystrokes("enter");
            pump(vcx);
            client.with_state(|s| {
                s.projects
                    .get(&project)
                    .is_some_and(|p| questions_in_stack_order(p).len() == 2)
            })
        },
    );
    let answers: Vec<_> = client
        .project(project)
        .unwrap()
        .messages()
        .filter(|m| m.message.body == "free-form: Tomorrow")
        .map(|m| m.message.in_reply_to)
        .collect();
    assert_eq!(answers, [Some(cards[0].id)], "sent once, to its question");
}

#[test]
fn three_cards_fold_and_answer_by_number_click_and_free_form_in_order() {
    let (mut run, client, project, original) = three_cards();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first option is visible", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    assert_eq!(
        vcx.read(|cx| session.read(cx).open_count(project)),
        3,
        "the three questions are counted as open on the project's row"
    );
    icon_with_tip(&mut vcx, "dock-fold", "Collapse");
    click(&mut vcx, "dock-fold");
    assert!(
        bounds(&mut vcx, "question-option-1").is_none(),
        "the folded card reveals the chat"
    );
    click(&mut vcx, "dock-fold");
    assert!(bounds(&mut vcx, "question-option-1").is_some());
    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("2");
    pump(&mut vcx);
    for (i, expected) in ["Later", "Ready", "free-form: Tomorrow at noon"]
        .iter()
        .enumerate()
    {
        pump_for(
            &mut vcx,
            &client,
            ("the card's reply is stored", WAIT),
            |s| {
                let p = s.projects.get(&project)?;
                let reply = p.messages().find(|m| {
                    m.message.route == Route::BuilderToLead
                        && m.message.in_reply_to == Some(original[i].id)
                })?;
                assert_eq!(&reply.message.body, expected);
                (x100_client::questions::cards(p).len() == 2 - i).then_some(())
            },
        );
        if i == 0 {
            pump_until(&mut vcx, "the second card", |vcx| {
                bounds(vcx, "question-option-1").is_some()
            });
            click(&mut vcx, "question-option-1");
        } else if i == 1 {
            pump_until(&mut vcx, "the third card", |vcx| {
                bounds(vcx, "question-option-1").is_some()
            });
            click(&mut vcx, "composer-input");
            vcx.simulate_input("Tomorrow at noon");
            vcx.simulate_keystrokes("enter");
            pump(&mut vcx);
        }
    }
    pump_until(&mut vcx, "all cards close", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    let thread = bounds(&mut vcx, "chat-thread").expect("the thread is drawn");
    pump_until(&mut vcx, "the posts say what was answered", |vcx| {
        vcx.simulate_event(gpui::ScrollEvent {
            position: thread.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(150.))),
            ..Default::default()
        });
        bounds(vcx, "answered").is_some()
    });
    let pane = vcx
        .read(|cx| {
            let shell = window.read(cx).unwrap();
            shell.project(project).unwrap().chat.read(cx).thread()
        })
        .expect("the thread");
    let posts: Vec<String> = vcx.read(|cx| {
        pane.read(cx)
            .items_shown(cx)
            .into_iter()
            .map(|i| i.text)
            .collect()
    });
    let count = |text: &str| posts.iter().filter(|p| p.as_str() == text).count();
    for said in [
        "Which revoke case comes first?",
        "Later",
        "Ready",
        "Tomorrow at noon",
    ] {
        assert_eq!(count(said), 1, "{said:?} is said once in {posts:#?}");
    }
    assert!(
        !posts.iter().any(|p| p.contains("Wait for tomorrow")),
        "an answered question keeps no choices: {posts:#?}"
    );
}

#[test]
fn choosing_a_card_answered_elsewhere_keeps_the_draft_and_attachments_and_shows_an_error() {
    let (mut run, client, project, original) = three_cards();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the card", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });
    let composer = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .composer()
            .clone()
    });
    let path = run.daemon.dir.path().join("notes.txt");
    std::fs::write(&path, "Keep these notes").unwrap();
    composer.update(&mut vcx, |c, cx| {
        c.set_text("Keep my draft", cx);
        c.attach(vec![path], cx);
    });
    pump_until(&mut vcx, "the attachment", |vcx| {
        vcx.read(|cx| composer.read(cx).attachments().len() == 1)
    });
    run.rt
        .block_on(client.send_chat(project, "Answered elsewhere", vec![], Some(original[0].id)))
        .unwrap();
    pump_until(&mut vcx, "the other answer arrives", |vcx| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .session()
                .read(cx)
                .project(project, |p, _| x100_client::questions::cards(p).len() == 2)
                .unwrap_or(false)
        })
    });
    composer.update(&mut vcx, |c, cx| c.choose(original[0].id, 1, cx));
    pump(&mut vcx);
    vcx.read(|cx| {
        let c = composer.read(cx);
        assert!(c.error().unwrap().contains("already been answered"));
        assert_eq!(c.input_text(cx), "Keep my draft");
        assert_eq!(c.attachments().len(), 1);
    });
    assert!(
        !client
            .project(project)
            .unwrap()
            .messages()
            .any(|m| m.message.body == "Keep my draft")
    );
}
