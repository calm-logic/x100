mod common;
use common::*;
use x100_core::message::Route;
use x100_proto::CreateProject;

const SCRIPT: &str = include_str!("../../x100-orch/tests/scripts-single/questions.toml");

#[test]
fn three_cards_fold_and_answer_by_number_click_and_free_form_in_order() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&client, project));
    run.rt
        .block_on(client.send_chat(project, "Ask me three things", vec![], None))
        .unwrap();
    let original = run
        .rt
        .block_on(until(&client, project, "three decision cards", |p| {
            let cards = questions_in_stack_order(p);
            (cards.len() == 3).then_some(cards)
        }));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first option is visible", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    assert_eq!(
        vcx.read(|cx| session
            .read(cx)
            .needs()
            .iter()
            .filter(|i| matches!(
                i.waiting.kind,
                x100_core::fold::WaitingKind::Question { .. }
            ))
            .count()),
        3
    );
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
}

#[test]
fn choosing_a_card_answered_elsewhere_keeps_the_draft_and_attachments_and_shows_an_error() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&client, project));
    run.rt
        .block_on(client.send_chat(project, "Ask me three things", vec![], None))
        .unwrap();
    let original = run.rt.block_on(until(&client, project, "three cards", |p| {
        let cards = questions_in_stack_order(p);
        (cards.len() == 3).then_some(cards)
    }));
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
