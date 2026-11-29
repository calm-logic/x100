//! Decision cards above the composer, driven through the same window events as a builder.
mod common;
use common::*;
use x100_core::message::Route;
use x100_proto::CreateProject;

const SCRIPT: &str = include_str!("../../x100-orch/tests/scripts/questions.toml");

#[test]
fn three_cards_fold_and_answer_by_number_click_and_free_form_in_order() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            dir: None,
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.send_chat(project, "Ask me three things", vec![], None))
        .unwrap();
    let original = run
        .rt
        .block_on(until(&client, project, "three decision cards", |p| {
            let cards = x100_client::questions::cards(p);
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
    click(&mut vcx, "fold-question");
    assert!(
        bounds(&mut vcx, "question-option-1").is_none(),
        "the folded card reveals the chat"
    );
    click(&mut vcx, "fold-question");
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
                    m.message.route == Route::BuilderToCeo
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
        bounds(vcx, "question-card").is_none()
    });
}
