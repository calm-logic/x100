mod common;
use common::*;
use x100_core::message::Route;
use x100_proto::CreateProject;

use gpui::{
    Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    VisualTestContext,
};
use x100_app::chat::Composer;
use x100_client::Client;
use x100_client::questions::Card;
use x100_core::id::{MessageId, ProjectId};

const SCRIPT: &str = include_str!("../../x100-orch/tests/scripts-single/questions.toml");

const ASK: &str = "Ask me three things";
const NAMES: [&str; 3] = ["Order", "Alert", "Restart"];

fn three_cards() -> (Run, Client, ProjectId, Vec<Card>) {
    asked(&NAMES.iter().fold(SCRIPT.to_owned(), |script, name| {
        script.replacen("\"States\"", &format!("{name:?}"), 1)
    }))
}

fn asked(script: &str) -> (Run, Client, ProjectId, Vec<Card>) {
    let run = Run::scripted(script);
    let client = run.client();
    let (project, cards) = add_questions(&run, &client, "Project");
    (run, client, project, cards)
}

fn add_questions(run: &Run, client: &Client, name: &str) -> (ProjectId, Vec<Card>) {
    run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New { name: name.into() },
                settings: None,
            })
            .await
            .unwrap()
            .project;
        seed_request(client, project).await;
        client.send_chat(project, ASK, vec![], None).await.unwrap();
        let cards = until(client, project, "three decision cards", |p| {
            let cards = questions_in_stack_order(p);
            (cards.len() == 3).then_some(cards)
        })
        .await;
        (project, cards)
    })
}

fn open_chat(run: &mut Run, client: &Client) -> VisualTestContext {
    open_box(run, client).1
}

fn open_box(run: &mut Run, client: &Client) -> (Entity<Composer>, VisualTestContext) {
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first option is visible", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });
    (selected_composer(window, &vcx), vcx)
}

fn settle(vcx: &mut VisualTestContext) {
    vcx.executor()
        .advance_clock(x100_app::dock::DECIDE_AFTER * 2);
    pump(vcx);
}

fn attach(run: &Run, vcx: &mut VisualTestContext, composer: &Entity<Composer>, name: &str) {
    let path = run.daemon.dir.path().join(name);
    std::fs::write(&path, "Keep these notes").unwrap();
    let had = files(vcx, composer).len();
    composer.update(vcx, |c, cx| c.attach(vec![path], cx));
    pump_until(vcx, "the file is added", |vcx| {
        files(vcx, composer).len() == had + 1
    });
}

fn files(vcx: &VisualTestContext, composer: &Entity<Composer>) -> Vec<String> {
    vcx.read(|cx| {
        let files = composer.read(cx).attachments();
        files.iter().map(|f| f.name.clone()).collect()
    })
}

fn text(vcx: &VisualTestContext, composer: &Entity<Composer>) -> String {
    vcx.read(|cx| composer.read(cx).input_text(cx))
}

fn problem(vcx: &VisualTestContext, composer: &Entity<Composer>) -> String {
    vcx.read(|cx| composer.read(cx).error().unwrap_or_default().to_owned())
}

fn answered_elsewhere(
    run: &Run,
    vcx: &mut VisualTestContext,
    client: &Client,
    project: ProjectId,
    question: &Card,
    next: &Card,
) {
    run.rt
        .block_on(client.send_chat(project, "Elsewhere", vec![], Some(question.id)))
        .unwrap();
    card_shows(vcx, next);
}

fn card_shows(vcx: &mut VisualTestContext, card: &Card) {
    let item = leak(format!("dock-item-{}", card.id));
    pump_until(vcx, "the card shows", |vcx| bounds(vcx, item).is_some());
}

fn builder_said(client: &Client, project: ProjectId) -> Vec<(String, Option<MessageId>, usize)> {
    let p = client.project(project).unwrap();
    p.messages()
        .filter(|m| m.message.route == Route::BuilderToLead && m.message.body != ASK)
        .map(|m| {
            let m = &m.message;
            (m.body.clone(), m.in_reply_to, m.attachments.len())
        })
        .collect()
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
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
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
    says(&mut vcx, "Answering Alert \u{b7} 1 of 2");
    click(&mut vcx, "send");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: It is on"),
        Some(cards[1].id)
    );
    let third = leak(format!("dock-item-{}", cards[2].id));
    pump_until(&mut vcx, "the last card shows", |vcx| {
        bounds(vcx, third).is_some()
    });
    vcx.simulate_input("Still in the box");
    pump(&mut vcx);
    says(&mut vcx, "Answering Restart");
    assert_eq!(open_cards(&client, project), [cards[2].id]);

    drop(vcx);
    let mut again = open_chat(&mut run, &client);
    assert!(
        bounds(&mut again, third).is_some(),
        "a new window shows only what is open"
    );
    says(&mut again, "Answering Restart");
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
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
    click(&mut vcx, "send-apart");
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");

    click(&mut vcx, "send-apart");
    click(&mut vcx, "dock-fold");
    answer_button(&mut vcx, cards[0].id);
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
    assert!(
        bounds(&mut vcx, "question-option-1").is_some(),
        "Answer opens the folded card it names"
    );

    click(&mut vcx, "send-apart");
    answer_button(&mut vcx, cards[2].id);
    says(&mut vcx, "Answering Restart \u{b7} 3 of 3");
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
    says(&mut vcx, "Already answered: Order");
    assert!(
        bounds(&mut vcx, "composer-target-red").is_none(),
        "nothing was refused yet"
    );
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    let warning = bounds(&mut vcx, "composer-target-red").expect("the refusal is said in red");
    let words = bounds(&mut vcx, "composer-target: Already answered: Order")
        .expect("the line names the question");
    let window = vcx.update(|window, _| window.viewport_size());
    assert!(
        words.size.width > gpui::px(0.)
            && warning.contains(&words.center())
            && words.left() >= gpui::px(0.)
            && words.right() <= window.width
            && words.bottom() <= window.height,
        "the red line says it, in view: {words:?} in {warning:?} in {window:?}"
    );
    assert!(
        bounds(&mut vcx, "composer-error").is_none(),
        "one line says it, not two"
    );
    assert!(
        !client
            .project(project)
            .unwrap()
            .messages()
            .any(|m| m.message.body.contains("Mine")),
        "it is neither sent apart nor to the next question"
    );
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering Alert \u{b7} 1 of 2");
    assert!(bounds(&mut vcx, "composer-target-red").is_none());
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Mine"),
        Some(cards[1].id)
    );
}

#[test]
fn an_answer_that_fails_to_send_keeps_its_draft_its_card_and_its_question() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    type_text(&mut vcx, "Tomorrow");
    run.daemon.stop();
    vcx.simulate_keystrokes("enter");
    pump_until(&mut vcx, "the failure is said", |vcx| {
        bounds(vcx, "composer-error").is_some()
    });
    let said = problem(&vcx, &composer);
    assert!(
        said.starts_with("Not confirmed") && !said.contains("Not sent"),
        "a lost connection does not say whether the daemon took it: {said}"
    );
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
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
    let (mut run, client, project, original) =
        asked(&SCRIPT.replacen("\"Later\"", "\"free-form: Later\"", 1));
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
    settle(&mut vcx);
    vcx.simulate_keystrokes("2");
    pump(&mut vcx);
    for (i, expected) in ["free-form: Later", "Ready", "free-form: Tomorrow at noon"]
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
        "free-form: Later",
        "Ready",
        "Tomorrow at noon",
    ] {
        assert_eq!(count(said), 1, "{said:?} is said once in {posts:#?}");
    }
    for card in &original {
        let to = leak(format!("answers: {}", card.body));
        pump_until(&mut vcx, "the answer names its question", |vcx| {
            let at = bounds(vcx, "chat-thread").unwrap().center();
            vcx.simulate_event(gpui::ScrollEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-60.))),
                ..Default::default()
            });
            bounds(vcx, to).is_some()
        });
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

#[test]
fn a_choice_answers_its_own_card_and_leaves_the_draft_and_its_files_alone() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    type_text(&mut vcx, "Please ship on Wednesday.");
    attach(&run, &mut vcx, &composer, "notes.txt");
    answered_elsewhere(&run, &mut vcx, &client, project, &cards[0], &cards[1]);

    press(&mut vcx, "enter");
    assert!(bounds(&mut vcx, "composer-target-red").is_some());
    click(&mut vcx, "question-option-2");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "Later"),
        Some(cards[1].id)
    );
    card_shows(&mut vcx, &cards[2]);
    assert_eq!(text(&vcx, &composer), "Please ship on Wednesday.");
    assert_eq!(files(&vcx, &composer), ["notes.txt"]);
    says(&mut vcx, "Already answered: Order");

    assert!(bounds(&mut vcx, "composer-target-red").is_some());
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering Restart");
    click(&mut vcx, "question-option-1");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "Ready"),
        Some(cards[2].id)
    );
    pump_until(&mut vcx, "the last card leaves", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    assert_eq!(text(&vcx, &composer), "Please ship on Wednesday.");
    assert_eq!(files(&vcx, &composer), ["notes.txt"]);
    says(&mut vcx, "Already answered: Restart");
    click(&mut vcx, "send-apart");
    click(&mut vcx, "send");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "Please ship on Wednesday."),
        None
    );
    let with_files: Vec<_> = builder_said(&client, project)
        .into_iter()
        .filter(|(_, _, files)| *files > 0)
        .collect();
    assert_eq!(
        with_files,
        [("Please ship on Wednesday.".to_owned(), None, 1)],
        "the file went once, with its text"
    );
}

#[test]
fn looking_at_another_card_never_moves_a_draft_to_it() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    click(&mut vcx, "dock-next");
    card_shows(&mut vcx, &cards[1]);
    type_text(&mut vcx, "Still on");

    vcx.simulate_keystrokes("alt-down");
    card_shows(&mut vcx, &cards[2]);
    says(&mut vcx, "Answering Alert \u{b7} 2 of 3");
    assert!(bounds(&mut vcx, "answer-instead").is_some());
    vcx.simulate_keystrokes("alt-up alt-up");
    card_shows(&mut vcx, &cards[0]);
    says(&mut vcx, "Answering Alert \u{b7} 2 of 3");
    click(&mut vcx, "dock-next");
    click(&mut vcx, "dock-next");
    card_shows(&mut vcx, &cards[2]);
    says(&mut vcx, "Answering Alert \u{b7} 2 of 3");
    click(&mut vcx, "project-orb-Project");
    card_shows(&mut vcx, &cards[0]);
    says(&mut vcx, "Answering Alert \u{b7} 2 of 3");

    click(&mut vcx, "send-apart");
    vcx.simulate_keystrokes("alt-down");
    card_shows(&mut vcx, &cards[1]);
    says(&mut vcx, "Separate message, not an answer");
    vcx.simulate_keystrokes("enter");
    assert_eq!(reply_to(&mut vcx, &client, project, "Still on"), None);

    attach(&run, &mut vcx, &composer, "only-a-file.txt");
    vcx.simulate_keystrokes("alt-down");
    card_shows(&mut vcx, &cards[2]);
    settle(&mut vcx);
    says(&mut vcx, "Answering Alert \u{b7} 2 of 3");
    vcx.simulate_keystrokes("1");
    pump(&mut vcx);
    assert_eq!(files(&vcx, &composer), ["only-a-file.txt"]);
    assert_eq!(
        open_cards(&client, project).len(),
        3,
        "a digit beside a waiting file chooses nothing"
    );
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering Restart \u{b7} 3 of 3");
}

#[test]
fn detaching_a_file_preserves_the_text_and_the_other_file() {
    let (mut run, client, _, _) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    type_text(&mut vcx, "Keep my reply");
    attach(&run, &mut vcx, &composer, "first.txt");
    attach(&run, &mut vcx, &composer, "second.txt");
    let id = vcx.read(|cx| composer.read(cx).attachments()[0].id);
    click(&mut vcx, leak(format!("detach-{id}")));
    assert_eq!(files(&vcx, &composer), ["second.txt"]);
    assert_eq!(text(&vcx, &composer), "Keep my reply");
}

#[test]
fn edits_and_files_added_while_an_answer_is_on_its_way_stay_in_the_box() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    type_text(&mut vcx, "Tomorrow");
    attach(&run, &mut vcx, &composer, "first.txt");
    let late = run.daemon.dir.path().join("late.txt");
    std::fs::write(&late, "Added late").unwrap();
    composer.update(&mut vcx, |c, cx| {
        c.send(cx);
        c.send(cx);
        c.set_text("Tomorrow at noon", cx);
        c.attach(vec![late], cx);
        c.send(cx);
    });
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Tomorrow"),
        Some(cards[0].id)
    );
    card_shows(&mut vcx, &cards[1]);
    pump_until(&mut vcx, "the sent file leaves the box", |vcx| {
        files(vcx, &composer) == ["late.txt"]
    });
    assert_eq!(text(&vcx, &composer), "Tomorrow at noon");
    says(&mut vcx, "Already answered: Order");
    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert_eq!(
        builder_said(&client, project),
        [("free-form: Tomorrow".to_owned(), Some(cards[0].id), 1)],
        "pressing twice sent it once, and the rest waits for a choice"
    );
}

#[test]
fn an_answer_taken_late_leaves_the_same_words_typed_for_another_question() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    type_text(&mut vcx, "Yes");
    attach(&run, &mut vcx, &composer, "for-order.txt");
    let second = cards[1].id;
    vcx.update(|window, cx| {
        composer.update(cx, |c, cx| {
            c.send(cx);
            c.set_text("", cx);
            c.answer(second, window, cx);
        })
    });
    composer.update(&mut vcx, |c, cx| c.set_text("Yes", cx));
    assert_eq!(
        files(&vcx, &composer),
        ["for-order.txt"],
        "the first answer is still on its way"
    );

    pump_until(&mut vcx, "the first answer's file leaves the box", |vcx| {
        files(vcx, &composer).is_empty()
    });
    assert_eq!(text(&vcx, &composer), "Yes", "the new draft stays");
    pump_until(&mut vcx, "the first card leaves", |_| {
        open_cards(&client, project) == [cards[1].id, cards[2].id]
    });
    card_shows(&mut vcx, &cards[1]);
    says(&mut vcx, "Answering Alert \u{b7} 1 of 2");
    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("enter");
    pump_until(&mut vcx, "the second answer leaves the box", |vcx| {
        text(vcx, &composer).is_empty()
    });
    pump_until(&mut vcx, "both answers are stored", |_| {
        builder_said(&client, project).len() == 2
    });
    let said = builder_said(&client, project);
    for sent in [
        ("free-form: Yes".to_owned(), Some(cards[0].id), 1),
        ("free-form: Yes".to_owned(), Some(cards[1].id), 0),
    ] {
        assert!(said.contains(&sent), "{sent:?} in {said:?}");
    }
}

#[test]
fn a_digit_held_across_another_key_and_a_project_switch_cannot_answer_there() {
    let (mut run, client, first, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);
    let (second, more) = add_questions(&run, &client, "Another");
    pump_until(&mut vcx, "both projects", |vcx| {
        bounds(vcx, "project-Another").is_some()
    });
    click(&mut vcx, "project-Another");
    card_shows(&mut vcx, &more[0]);
    click(&mut vcx, "project-Project");
    card_shows(&mut vcx, &cards[0]);
    click(&mut vcx, "composer-input");
    settle(&mut vcx);
    vcx.simulate_keystrokes("1");
    card_shows(&mut vcx, &cards[1]);
    press(&mut vcx, "left");
    click(&mut vcx, "project-Another");
    card_shows(&mut vcx, &more[0]);
    click(&mut vcx, "composer-input");
    settle(&mut vcx);
    keep_holding(&mut vcx, "1");
    assert_eq!(open_cards(&client, first), [cards[1].id, cards[2].id]);
    assert_eq!(
        open_cards(&client, second),
        more.iter().map(|c| c.id).collect::<Vec<_>>()
    );
    let_go(&mut vcx, "1");
    press(&mut vcx, "1");
    card_shows(&mut vcx, &more[1]);
    assert_eq!(open_cards(&client, second), [more[1].id, more[2].id]);
}

#[test]
fn a_held_digit_answers_one_question_and_the_next_waits_for_a_fresh_press() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    click(&mut vcx, "composer-input");
    settle(&mut vcx);
    vcx.simulate_keystrokes("1");
    card_shows(&mut vcx, &cards[1]);
    keep_holding(&mut vcx, "1");
    assert_eq!(open_cards(&client, project), [cards[1].id, cards[2].id]);
    assert_eq!(text(&vcx, &composer), "", "a held digit is not typed");

    let_go(&mut vcx, "1");
    repeat_marked_as_held(&mut vcx, "1");
    pump(&mut vcx);
    std::thread::sleep(std::time::Duration::from_millis(200));
    pump(&mut vcx);
    assert_eq!(
        open_cards(&client, project),
        [cards[1].id, cards[2].id],
        "a press the platform marks as held is never the first"
    );

    let_go(&mut vcx, "1");
    press(&mut vcx, "1");
    card_shows(&mut vcx, &cards[2]);
    settle(&mut vcx);
    vcx.simulate_keystrokes("1");
    pump_until(&mut vcx, "the last card leaves", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    keep_holding(&mut vcx, "1");
    assert_eq!(
        text(&vcx, &composer),
        "",
        "nor once every question is answered"
    );
    assert_eq!(builder_said(&client, project).len(), 3);
}

#[test]
fn tab_stays_in_the_project_picker_and_in_settings_over_a_waiting_question() {
    let (mut run, client, project, _) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    assert!(
        bounds(&mut vcx, "compact-panes").is_none(),
        "the chat shows beside the sidebar, under what opens over it"
    );
    settle(&mut vcx);
    for (button, over) in [
        ("new-project", "project-picker"),
        ("daemon-settings-open", "daemon-settings-modal"),
    ] {
        click(&mut vcx, button);
        pump_until(&mut vcx, "it opens", |vcx| bounds(vcx, over).is_some());
        for step in ["tab", "shift-tab"] {
            for _ in 0..12 {
                press(&mut vcx, step);
                press_space_without_typing(&mut vcx);
            }
        }
        assert_eq!(open_cards(&client, project).len(), 3, "under {over}");
        assert!(builder_said(&client, project).is_empty(), "under {over}");
        vcx.simulate_input("repos");
        pump(&mut vcx);
        assert_eq!(text(&vcx, &composer), "", "typed under {over}");
        press(&mut vcx, "escape");
        assert!(
            bounds(&mut vcx, over).is_none(),
            "Escape reaches {over}, so the keys are still in it"
        );
    }
}

fn press_space_without_typing(vcx: &mut VisualTestContext) {
    vcx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    let_go(vcx, "space");
    pump(vcx);
}

#[test]
fn a_press_meant_for_the_last_card_does_not_answer_the_next() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    let option = bounds(&mut vcx, "question-option-1").unwrap().center();
    vcx.simulate_mouse_down(option, MouseButton::Left, Modifiers::none());
    answered_elsewhere(&run, &mut vcx, &client, project, &cards[0], &cards[1]);
    vcx.simulate_mouse_up(option, MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    assert_eq!(open_cards(&client, project), [cards[1].id, cards[2].id]);

    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("1");
    pump(&mut vcx);
    assert_eq!(open_cards(&client, project), [cards[1].id, cards[2].id]);
    assert_eq!(text(&vcx, &composer), "");

    click(&mut vcx, "question-option-1");
    card_shows(&mut vcx, &cards[2]);
    let again = bounds(&mut vcx, "question-option-1").unwrap().center();
    vcx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: again,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: again,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    pump(&mut vcx);
    assert_eq!(
        open_cards(&client, project),
        [cards[2].id],
        "the second press of a double click answers nothing"
    );
}

#[test]
fn digits_typed_in_another_field_of_the_box_choose_nothing_and_tab_reaches_its_buttons() {
    let (mut run, client, project, cards) = three_cards();
    let (_, mut vcx) = open_box(&mut run, &client);
    settle(&mut vcx);
    click(&mut vcx, "model-picker");
    vcx.simulate_input("1");
    press(&mut vcx, "1");
    pump(&mut vcx);
    assert_eq!(open_cards(&client, project).len(), 3, "the model search");
    click(&mut vcx, "composer-input");
    assert!(bounds(&mut vcx, "model-picker-popover").is_none());

    let broken = run.daemon.dir.path().join("no-dialog");
    run.cx
        .update(|cx| cx.set_global(x100_app::platform::FileDialog::Windows { powershell: broken }));
    icon_with_tip(&mut vcx, "add-files", "Attach files");
    click(&mut vcx, "add-files");
    pump_until(&mut vcx, "the path field opens", |vcx| {
        bounds(vcx, "attach-path").is_some()
    });
    press(&mut vcx, "1");
    pump(&mut vcx);
    assert_eq!(open_cards(&client, project).len(), 3, "the path field");
    click(&mut vcx, "add-files");

    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("tab");
    press(&mut vcx, "enter");
    pump_until(
        &mut vcx,
        "Tab reaches Attach files and Enter opens the path field",
        |vcx| bounds(vcx, "attach-path").is_some(),
    );
    click(&mut vcx, "add-files");
    click(&mut vcx, "composer-input");
    press(&mut vcx, "1");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "Ready"),
        Some(cards[0].id),
        "the text has the keys again"
    );
}

#[test]
fn a_digit_held_while_selecting_text_cannot_answer_when_the_composer_gets_focus() {
    let (mut run, client, project, cards) = three_cards();
    let mut vcx = open_chat(&mut run, &client);
    settle(&mut vcx);
    let body = bounds(&mut vcx, "dock-body").unwrap();
    let position = body.origin + gpui::point(gpui::px(18.), gpui::px(8.));
    vcx.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    assert_eq!(
        vcx.update(|window, cx| x100_app::select::selected_text(window, cx))
            .as_deref(),
        Some("Which")
    );
    vcx.simulate_keystrokes("1");
    click(&mut vcx, "composer-input");
    keep_holding(&mut vcx, "1");
    assert_eq!(
        open_cards(&client, project),
        cards.iter().map(|c| c.id).collect::<Vec<_>>()
    );
    let_go(&mut vcx, "1");
    press(&mut vcx, "1");
    card_shows(&mut vcx, &cards[1]);
}

fn nothing_of_the_cards_is_on_screen(vcx: &mut VisualTestContext, cards: &[Card]) {
    for gone in [
        "dock",
        "dock-header",
        "dock-fold",
        "question-option-1",
        "dock-at-1-of-1",
        "composer-target",
    ] {
        assert!(bounds(vcx, gone).is_none(), "{gone} is still on screen");
    }
    for card in cards {
        let item = leak(format!("dock-item-{}", card.id));
        assert!(bounds(vcx, item).is_none(), "{item} is still on screen");
    }
}

#[test]
fn answers_from_another_client_clear_every_part_of_the_cards() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");

    answered_elsewhere(&run, &mut vcx, &client, project, &cards[0], &cards[1]);
    says(&mut vcx, "Answering Alert \u{b7} 1 of 2");
    assert!(bounds(&mut vcx, "dock-at-1-of-2").is_some());

    answered_elsewhere(&run, &mut vcx, &client, project, &cards[1], &cards[2]);
    says(&mut vcx, "Answering Restart");
    assert!(bounds(&mut vcx, "dock-at-1-of-1").is_some());

    run.rt
        .block_on(client.send_chat(project, "Last one", vec![], Some(cards[2].id)))
        .unwrap();
    pump_until(&mut vcx, "the last card leaves", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    nothing_of_the_cards_is_on_screen(&mut vcx, &cards);
    assert!(open_cards(&client, project).is_empty());
    assert_eq!(text(&vcx, &composer), "");
}

fn waiting_without_a_result() -> String {
    let parked = SCRIPT.replace(
        "progress = { note = \"Asked three things.\", done = 10 } } } },",
        "progress = { note = \"Asked three things.\", done = 10 } } }, shown = \"call\" },\n  { stall = true },",
    );
    assert_ne!(parked, SCRIPT, "the lead's wait was found");
    parked
}

#[test]
fn a_lead_parked_in_wait_shows_idle_words_and_no_timer_not_a_running_turn() {
    let (mut run, client, project, cards) = asked(&waiting_without_a_result());
    let mut vcx = open_chat(&mut run, &client);
    let idle = "current-step: Idle, waiting for your answer";
    pump_until(
        &mut vcx,
        "the lead is idle and waits for the owner",
        |vcx| bounds(vcx, idle).is_some(),
    );
    assert!(
        bounds(&mut vcx, "working-time").is_none(),
        "no running timer"
    );
    assert!(bounds(&mut vcx, "current-step: Waiting for updates").is_none());

    for card in &cards {
        run.rt
            .block_on(client.send_chat(project, "Elsewhere", vec![], Some(card.id)))
            .unwrap();
    }
    pump_until(&mut vcx, "the lead only waits for updates", |vcx| {
        bounds(vcx, "current-step: Idle, waiting for updates").is_some()
    });
    assert!(bounds(&mut vcx, idle).is_none());
    assert!(
        bounds(&mut vcx, "working-time").is_none(),
        "no running timer"
    );
}

#[test]
fn one_switch_moves_an_empty_composer_between_the_card_and_a_new_message() {
    let (mut run, client, project, cards) = three_cards();
    let (composer, mut vcx) = open_box(&mut run, &client);
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
    assert!(bounds(&mut vcx, "answer-instead").is_none());

    click(&mut vcx, "send-apart");
    says(&mut vcx, "Separate message, not an answer");
    assert!(bounds(&mut vcx, "send-apart").is_none());
    assert!(bounds(&mut vcx, "answer-instead").is_some());
    assert!(
        bounds(&mut vcx, "question-option-1").is_some(),
        "the card stays open"
    );

    vcx.simulate_keystrokes("1");
    pump(&mut vcx);
    assert_eq!(
        text(&vcx, &composer),
        "1",
        "a digit is text in a new message"
    );
    assert_eq!(open_cards(&client, project).len(), 3);
    says(&mut vcx, "Separate message, not an answer");
    vcx.simulate_keystrokes("enter");
    assert_eq!(reply_to(&mut vcx, &client, project, "1"), None);
    assert_eq!(
        open_cards(&client, project),
        [cards[0].id, cards[1].id, cards[2].id]
    );
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");

    click(&mut vcx, "send-apart");
    click(&mut vcx, "answer-instead");
    says(&mut vcx, "Answering Order \u{b7} 1 of 3");
    type_text(&mut vcx, "Back to the card");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Back to the card"),
        Some(cards[0].id)
    );
}

#[test]
fn long_and_right_to_left_cards_and_drafts_survive_an_answer_from_elsewhere() {
    let names = [
        "\u{62a}\u{631}\u{62a}\u{64a}\u{628} \u{627}\u{644}\u{639}\u{645}\u{644}",
        "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{3068}\u{3066}\u{3082}\u{9577}\u{3044}\u{898b}\u{51fa}\u{3057}\u{306e}\u{4f8b}\u{3067}\u{3059}\u{3001}\u{884c}\u{672b}\u{3092}\u{8d85}\u{3048}\u{308b}\u{307e}\u{3067}\u{7d9a}\u{304d}\u{307e}\u{3059}",
        "Restart",
    ];
    let script = names.iter().fold(SCRIPT.to_owned(), |script, name| {
        script.replacen("\"States\"", &format!("{name:?}"), 1)
    });
    let (mut run, client, project, cards) = asked(&script);
    let (composer, mut vcx) = open_box(&mut run, &client);
    let draft = "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645} hello \u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    type_text(&mut vcx, draft);
    says(&mut vcx, &format!("Answering {} \u{b7} 1 of 3", names[0]));

    answered_elsewhere(&run, &mut vcx, &client, project, &cards[0], &cards[1]);
    says(&mut vcx, &format!("Already answered: {}", names[0]));
    assert_eq!(text(&vcx, &composer), draft, "the draft is not lost");

    click(&mut vcx, "send-apart");
    says(&mut vcx, "Separate message, not an answer");
    vcx.simulate_keystrokes("enter");
    assert_eq!(reply_to(&mut vcx, &client, project, draft), None);
    assert_eq!(text(&vcx, &composer), "");
    assert_eq!(open_cards(&client, project), [cards[1].id, cards[2].id]);
    says(&mut vcx, &format!("Answering {} \u{b7} 1 of 2", names[1]));
}

fn last_card_open() -> (Run, Client, ProjectId, Vec<Card>, VisualTestContext) {
    let (mut run, client, project, cards) = three_cards();
    let (_, mut vcx) = open_box(&mut run, &client);
    answered_elsewhere(&run, &mut vcx, &client, project, &cards[0], &cards[1]);
    answered_elsewhere(&run, &mut vcx, &client, project, &cards[1], &cards[2]);
    says(&mut vcx, "Answering Restart");
    (run, client, project, cards, vcx)
}

#[test]
fn choosing_an_option_on_the_last_card_clears_every_part_of_it() {
    let (run, client, project, cards, mut vcx) = last_card_open();
    settle(&mut vcx);
    click(&mut vcx, "question-option-1");
    pump_until(&mut vcx, "the last card leaves", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    nothing_of_the_cards_is_on_screen(&mut vcx, &cards);
    assert!(open_cards(&client, project).is_empty());
    drop(run);
}

#[test]
fn a_typed_answer_to_the_last_card_clears_every_part_of_it_and_the_box_writes_new_messages() {
    let (run, client, project, cards, mut vcx) = last_card_open();
    type_text(&mut vcx, "Typed");
    vcx.simulate_keystrokes("enter");
    pump_until(&mut vcx, "the last card leaves", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    nothing_of_the_cards_is_on_screen(&mut vcx, &cards);
    assert_eq!(
        reply_to(&mut vcx, &client, project, "free-form: Typed"),
        Some(cards[2].id)
    );
    type_text(&mut vcx, "Plain");
    vcx.simulate_keystrokes("enter");
    assert_eq!(reply_to(&mut vcx, &client, project, "Plain"), None);
    drop(run);
}

#[test]
fn answers_recorded_while_the_app_was_disconnected_clear_the_cards_once_it_is_back() {
    let (mut run, client, project, cards) = three_cards();
    let (_, mut vcx) = open_box(&mut run, &client);
    run.daemon.stop();
    pump(&mut vcx);
    run.daemon.restart(START);
    let other = run.client();
    for card in &cards {
        run.rt
            .block_on(other.send_chat(project, "Elsewhere", vec![], Some(card.id)))
            .unwrap();
    }
    pump_until(&mut vcx, "the cards leave", |vcx| {
        bounds(vcx, "dock").is_none()
    });
    nothing_of_the_cards_is_on_screen(&mut vcx, &cards);
}
