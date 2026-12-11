mod common;

use common::card_kinds::{self, Kind};
use common::*;

fn a_card_is_drawn_with_its_buttons_and_one_press_settles_it(kind: Kind) {
    let case = kind.case();
    let mut run = Run::scripted(card_kinds::SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(card_kinds::open(&client, kind));
    let (window, mut vcx) = run.open(client.clone());
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(project, cx));

    let card = drawn_card(window, &mut vcx, project, "the open card", |c| {
        kind.is(&c.waiting) && c.settled.is_none()
    });
    assert_eq!(card.label, case.label, "{card:?}");
    assert_eq!(card.acts, case.acts, "{card:?}");
    for act in case.acts {
        assert!(
            bounds(&mut vcx, leak(card.button(*act))).is_some(),
            "{} is drawn on {card:?}",
            x100_client::waiting::act(*act)
        );
    }

    run.rt
        .block_on(card_kinds::before_press(&client, project, kind));
    match case.press {
        Some((act, _)) => click(&mut vcx, leak(card.button(act))),
        None => run
            .rt
            .block_on(card_kinds::settle_by_message(&client, project)),
    }
    let settled = drawn_card(window, &mut vcx, project, "the card is settled", |c| {
        c.key == card.key && c.settled.is_some()
    });
    let words = settled.settled.clone().unwrap();
    assert!(words.starts_with(case.settled), "{words}");
    assert!(settled.acts.is_empty(), "{settled:?}");
    for act in case.acts {
        assert!(
            bounds(&mut vcx, leak(card.button(*act))).is_none(),
            "a settled card has no {}",
            x100_client::waiting::act(*act)
        );
    }
    assert!(bounds(&mut vcx, leak(format!("{}-settled", card.selector()))).is_some());
}

#[test]
fn a_check_that_could_not_run_is_a_card_and_check_again_settles_it() {
    a_card_is_drawn_with_its_buttons_and_one_press_settles_it(Kind::Check);
}

#[test]
fn a_review_run_that_cannot_see_the_work_is_a_card_and_look_again_settles_it() {
    a_card_is_drawn_with_its_buttons_and_one_press_settles_it(Kind::CannotSee);
}

#[test]
fn a_failed_report_to_the_builder_is_a_card_and_approve_settles_it() {
    a_card_is_drawn_with_its_buttons_and_one_press_settles_it(Kind::GaveUp);
}

#[test]
fn a_failed_after_merge_command_is_a_card_and_run_it_again_settles_it() {
    a_card_is_drawn_with_its_buttons_and_one_press_settles_it(Kind::AfterMerge);
}

#[test]
fn an_unanswered_message_is_a_card_whose_buttons_open_places_and_a_new_message_settles_it() {
    a_card_is_drawn_with_its_buttons_and_one_press_settles_it(Kind::Unanswered);
}
