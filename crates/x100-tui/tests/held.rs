mod common;

use x100_client::stack::{self, Item};

use std::time::Duration;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::action::ActionState;
use x100_core::message::Route;
use x100_core::time::Clock;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

const SECOND: Duration = Duration::from_secs(1);

fn state(run: &Run, project: x100_core::id::ProjectId) -> x100_core::fold::ProjectState {
    run.client.project(project).expect("the project")
}

fn first_line_of(text: &str, what: &str) -> Option<usize> {
    text.lines().position(|l| l.contains(what))
}

#[test]
fn a_mixed_stack_is_decided_in_order_from_the_dock_above_the_input() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    let text = screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    let shown = stack::items(&state(&run, s.project), &Default::default());
    let first = shown
        .iter()
        .find_map(Item::approval)
        .expect("an approval is first");
    assert!(
        text.contains(&format!("{} wants to {}", first.name, first.what)),
        "{text}"
    );
    let dock = first_line_of(&text, "Approval · 1 of 3").unwrap();
    let input = first_line_of(&text, "Message the project lead").unwrap();
    assert!(dock < input, "the dock is above the input:\n{text}");

    screen.clock.advance(SECOND);
    screen.alt(KeyCode::Char('y'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            let p = c.projects.get(&s.project)?;
            (p.action(s.first)?.state == ActionState::CarriedOut).then_some(())
        }))
        .expect("Alt+Y approved the first item");
    let text = screen.wait_for("the question is next", |t| t.contains("Decision · 1 of 2"));
    assert!(text.contains("Which state first?"), "{text}");
    assert!(text.contains("1. Ready (Recommended)"), "{text}");

    screen.type_text("2");
    screen.press(KeyCode::Enter);
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            let p = c.projects.get(&s.project)?;
            p.messages()
                .find(|m| {
                    m.message.route == Route::BuilderToLead
                        && m.message.in_reply_to == Some(s.question)
                })
                .map(|m| assert_eq!(m.message.body, "Later"))
        }))
        .expect("the number answered the question on screen");
    let text = screen.wait_for("the last approval", |t| t.contains("Approval · 1 of 1"));
    let shown = stack::items(&state(&run, s.project), &Default::default());
    let last = shown
        .iter()
        .find_map(Item::approval)
        .expect("the last approval is on screen");
    assert_eq!(last.action, s.last);
    assert!(
        text.contains(&format!("{} wants to {}", last.name, last.what)),
        "{text}"
    );

    screen.clock.advance(SECOND);
    screen.alt(KeyCode::Char('n'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            let p = c.projects.get(&s.project)?;
            (p.action(s.last)?.state == ActionState::Denied).then_some(())
        }))
        .expect("Alt+N denied the last item");
    let text = screen.wait_for("the dock is gone", |t| {
        !t.contains("Approval · ") && !t.contains("Decision · ")
    });
    assert!(
        state(&run, s.project)
            .jobs()
            .all(|j| !format!("{j:?}").contains("specs/brief.md#launch")),
        "the denied job was never scheduled\n{text}"
    );
}

#[test]
fn alt_arrows_move_through_the_stack_and_alt_y_acts_on_the_item_shown() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    screen.alt(KeyCode::Down);
    let text = screen.wait_for("the question", |t| t.contains("Decision · 2 of 3"));
    assert!(text.contains("Which state first?"), "{text}");
    screen.clock.advance(SECOND);
    screen.alt(KeyCode::Char('y'));
    screen.alt(KeyCode::Char('n'));
    std::thread::sleep(Duration::from_millis(300));
    let p = state(&run, s.project);
    assert!(
        p.held_actions().count() == 2,
        "Alt+Y and Alt+N do nothing on a question"
    );
    screen.alt(KeyCode::Down);
    screen.wait_for("the last", |t| t.contains("Approval · 3 of 3"));
    screen.alt(KeyCode::Down);
    screen.wait_for("it stops at the end", |t| t.contains("Approval · 3 of 3"));
    screen.alt(KeyCode::Up);
    screen.alt(KeyCode::Up);
    screen.wait_for("back at the start", |t| t.contains("Approval · 1 of 3"));
}

#[test]
fn alt_y_in_the_first_second_after_an_item_appears_does_nothing() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    screen.clock.advance(SECOND / 2);
    screen.alt(KeyCode::Char('y'));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        state(&run, s.project).action(s.first).unwrap().state,
        ActionState::Held,
        "half a second is too soon"
    );
    screen.clock.advance(SECOND / 2);
    screen.alt(KeyCode::Char('y'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            let p = c.projects.get(&s.project)?;
            (p.action(s.first)?.state == ActionState::CarriedOut).then_some(())
        }))
        .expect("a full second later it approves");
}

#[test]
fn a_new_hold_while_one_is_shown_keeps_the_dock_and_the_typed_input() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    screen.type_text("half an answer");
    run.at(START + Duration::from_secs(180));
    run.rt
        .block_on(run.client.send_chat(s.project, "Third round", vec![], None))
        .expect("the third message is sent");
    let text = screen.wait_for("the count grows", |t| t.contains("Approval · 1 of 4"));
    assert!(text.contains("half an answer"), "{text}");
    assert_eq!(
        state(&run, s.project).held_actions().count(),
        3,
        "two approvals were held, and a third arrived"
    );
}

#[test]
fn an_item_decided_elsewhere_leaves_the_dock_with_no_notice() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    run.rt
        .block_on(run.client.decide_action(
            s.project,
            s.first,
            x100_core::action::Decision::Approved,
        ))
        .expect("approved elsewhere");
    let text = screen.wait_for("the next item shows", |t| t.contains("Decision · 1 of 2"));
    assert!(screen.tui.app.notice.is_none(), "{text}");
    screen.clock.advance(SECOND);
    screen.alt(KeyCode::Down);
    screen.wait_for("the last", |t| t.contains("Approval · 2 of 2"));
    run.rt
        .block_on(
            run.client
                .decide_action(s.project, s.last, x100_core::action::Decision::Denied),
        )
        .expect("denied elsewhere");
    let text = screen.wait_for("the question shows", |t| t.contains("Decision · 1 of 1"));
    assert!(screen.tui.app.notice.is_none(), "{text}");
}

#[test]
fn a_plain_line_with_an_approval_on_screen_goes_to_the_lead_and_the_approval_stays_held() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    screen.type_text("2");
    screen.press(KeyCode::Enter);
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            let p = c.projects.get(&s.project)?;
            p.messages()
                .find(|m| m.message.route == Route::BuilderToLead && m.message.body == "2")
                .map(|m| assert_eq!(m.message.in_reply_to, None))
        }))
        .expect("the line went to the lead as an ordinary message");
    let p = state(&run, s.project);
    assert_eq!(p.action(s.first).unwrap().state, ActionState::Held);
    assert!(p.open_questions().any(|m| m.message.id == s.question));
    screen.wait_for("the stack is as it was", |t| {
        t.contains("Approval · 1 of 3")
    });
}

#[test]
fn the_dock_stays_in_place_while_the_chat_scrolls() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 24);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    let mut before = screen.text();
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        let now = screen.text();
        if now == before {
            break;
        }
        before = now;
    }
    let at = first_line_of(&before, "Approval · 1 of 3").unwrap();
    for _ in 0..3 {
        screen.press(KeyCode::PageUp);
    }
    let after = screen.text();
    assert_eq!(
        first_line_of(&after, "Approval · 1 of 3"),
        Some(at),
        "{after}"
    );
    let above = |t: &str| t.lines().take(at).collect::<Vec<_>>().join("\n");
    assert_ne!(above(&before), above(&after), "PageUp scrolled the chat");
    assert!(after.contains("Message the project lead"), "{after}");
}

#[test]
fn a_long_request_takes_two_fifths_of_the_body_at_most_and_scrolls_inside_the_dock() {
    let mut run = Run::scripted(STACK_SCRIPT, &[]);
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Fernleaf".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(run.client.send_chat(project, "Hello there", vec![], None))
        .unwrap();
    run.settle(project);
    let action = run.holding_a_command(project, 40);
    run.rt
        .block_on(run.client.wait_for(WAIT, |c| {
            (c.projects.get(&project)?.action(action)?.state == ActionState::Held).then_some(())
        }))
        .expect("the command is held");
    let mut screen = run.tui_sized(Remember::none(), 120, 30);
    screen.tui.app.open_project(project);
    let text = screen.wait_for("the approval", |t| t.contains("Approval · 1 of 1"));
    let start = first_line_of(&text, "Approval · 1 of 1").unwrap();
    let input = first_line_of(&text, "Message the project lead").unwrap();
    let rows = input - start;
    assert!(
        rows <= 30 * 2 / 5,
        "the dock takes {rows} of 30 rows:\n{text}"
    );
    assert!(text.contains("more lines"), "{text}");
    assert!(text.contains("step 001"), "{text}");
    assert!(!text.contains("step 040"), "{text}");
    let input_rows = text.lines().count() - input;
    assert!(input_rows >= 3, "the input keeps its box:\n{text}");

    let mut last = text;
    for _ in 0..20 {
        screen.alt(KeyCode::PageDown);
        last = screen.text();
        if last.contains("step 040") {
            break;
        }
    }
    assert!(
        last.contains("step 040"),
        "Alt+PgDn reaches the end:\n{last}"
    );
    assert!(
        last.contains("Approval · 1 of 1"),
        "the header stays:\n{last}"
    );
    let start = first_line_of(&last, "Approval · 1 of 1").unwrap();
    let input = first_line_of(&last, "Message the project lead").unwrap();
    assert!(
        input - start <= 30 * 2 / 5,
        "the dock keeps its size:\n{last}"
    );
}

#[test]
fn there_is_no_held_tab_and_a_and_d_type_letters_in_the_chat() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    let text = screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    let tabs = text
        .lines()
        .find(|l| l.contains("Chat") && l.contains("Agents"))
        .expect("the tab bar");
    assert!(!tabs.contains("Held"), "{tabs}");
    assert_eq!(Tab::from_name("Held"), None);
    screen.type_text("ad");
    assert_eq!(
        screen.tui.app.project_ui().unwrap().draft.input.text(),
        "ad",
        "the letters went into the input"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        matches!(
            state(&run, s.project).action(s.first).unwrap().state,
            ActionState::Held
        ),
        "a did not approve"
    );
    assert_eq!(
        state(&run, s.project).held_actions().count(),
        2,
        "d did not deny"
    );
}

#[test]
fn the_dock_says_the_time_since_the_item_waited_and_the_clock_it_reads_is_the_apps() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 200, 48);
    screen.tui.app.open_project(s.project);
    let text = screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    let since = state(&run, s.project).action(s.first).unwrap().proposed;
    let zone = x100_client::words::local_zone();
    let expected = x100_client::words::when(since, screen.clock.now(), &zone);
    assert!(text.contains(&format!("since {expected}")), "{text}");
    assert!(
        text.contains("Alt+Y approve") && text.contains("Ctrl-Y copies a message"),
        "{text}"
    );
    assert_eq!(text.matches("Tab next").count(), 1, "{text}");
}
