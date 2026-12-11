mod common;

use common::card_kinds::{self, Kind};
use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_client::waiting;
use x100_tui::remember::Remember;

fn a_card_is_drawn_with_its_keys_and_one_key_settles_it(kind: Kind) {
    let case = kind.case();
    let run = Run::scripted(card_kinds::SCRIPT, &[]);
    run.long_waits();
    let project = run.rt.block_on(card_kinds::open(&run.client, kind));
    let title = run
        .client
        .with_state(|s| {
            let p = s.projects.get(&project)?;
            let w = waiting::open(p, &s.daemon)
                .into_iter()
                .find(|w| kind.is(w))?;
            Some(waiting::title(Some(p), &s.daemon, &w))
        })
        .expect("the open need");
    let head: String = title.chars().take(30).collect();
    let mut screen = run.tui_sized(Remember::none(), 200, 60);
    screen.tui.app.open_project(project);
    let label = format!("■ {}", case.label);
    let chat = screen.wait_for("the card with its keys", |t| {
        t.contains(&label) && t.contains(&head) && case.keys.iter().all(|k| t.contains(k))
    });
    assert!(!chat.contains(case.settled), "{chat}");

    let card = select_card(&mut screen, case.label);
    assert!(kind.is(&card), "{card:?}");
    let selected = screen.text();
    for key in case.keys {
        let (keys, act) = key.trim_start_matches('[').split_once("] ").unwrap();
        let hint = format!("{keys} {}", act.to_lowercase());
        assert!(footer(&selected).contains(&hint), "{hint}: {selected}");
    }

    run.rt
        .block_on(card_kinds::before_press(&run.client, project, kind));
    match case.press {
        Some((_, letter)) => screen.alt(KeyCode::Char(letter)),
        None => run
            .rt
            .block_on(card_kinds::settle_by_message(&run.client, project)),
    }
    let text = screen.wait_for("the card says how it was settled", |t| {
        t.contains(case.settled)
    });
    let at = text.find(case.settled).unwrap();
    let above = text[..at].rfind(&label).expect("the settled card's label");
    let settled = &text[above..at];
    assert!(settled.contains(&head), "{settled}");
    assert!(
        !settled.contains("[Alt+") && !settled.contains("[Enter]"),
        "a settled card has no keys: {settled}"
    );
}

#[test]
fn a_check_that_could_not_run_is_a_card_and_alt_g_settles_it() {
    a_card_is_drawn_with_its_keys_and_one_key_settles_it(Kind::Check);
}

#[test]
fn a_review_run_that_cannot_see_the_work_is_a_card_and_alt_l_settles_it() {
    a_card_is_drawn_with_its_keys_and_one_key_settles_it(Kind::CannotSee);
}

#[test]
fn a_failed_report_to_the_builder_is_a_card_and_alt_a_settles_it() {
    a_card_is_drawn_with_its_keys_and_one_key_settles_it(Kind::GaveUp);
}

#[test]
fn a_failed_after_merge_command_is_a_card_and_alt_m_settles_it() {
    a_card_is_drawn_with_its_keys_and_one_key_settles_it(Kind::AfterMerge);
}

#[test]
fn an_unanswered_message_is_a_card_and_a_new_message_settles_it() {
    a_card_is_drawn_with_its_keys_and_one_key_settles_it(Kind::Unanswered);
}
