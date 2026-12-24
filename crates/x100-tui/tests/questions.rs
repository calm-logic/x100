mod common;
#[path = "../../x100d/tests/common/until.rs"]
#[allow(dead_code)]
mod until;
use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::message::Route;
use x100_proto::CreateProject;
use x100_tui::remember::Remember;

#[test]
fn cards_show_numbered_options_and_accept_number_then_text() {
    let run = Run::scripted(
        include_str!("../../x100-orch/tests/scripts-single/questions.toml"),
        &[],
    );
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&run.client, project));
    run.rt
        .block_on(
            run.client
                .send_chat(project, "Ask me three things", vec![], None),
        )
        .unwrap();
    let original = run
        .rt
        .block_on(until::until(&run.client, project, "three cards", |p| {
            let cards = in_stack_order(p);
            (cards.len() == 3).then_some(cards)
        }));
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(project);
    let shown = screen.wait_for("the first decision", |t| t.contains("Decision · 1 of 3"));
    assert!(
        shown.contains("1. Ready (Recommended)") && shown.contains("2. Later"),
        "{shown}"
    );
    screen.type_text("2");
    screen.press(KeyCode::Enter);
    for (i, expected) in ["Later", "free-form: Tomorrow"].iter().enumerate() {
        run.rt
            .block_on(run.client.wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let m = p.messages().find(|m| {
                    m.message.route == Route::BuilderToLead
                        && m.message.in_reply_to == Some(original[i].id)
                })?;
                assert_eq!(&m.message.body, expected);
                Some(())
            }))
            .expect("the card answer");
        if i == 0 {
            screen.wait_for("the next card", |t| t.contains("Decision · 1 of 2"));
            screen.wait_for("the post says what was answered", |t| {
                t.contains("Answered: Later")
            });
            screen.type_text("Tomorrow");
            screen.press(KeyCode::Enter);
        }
    }
    let shown = screen.wait_for("one card left", |t| t.contains("Decision · 1 of 1"));
    assert!(shown.contains(&original[2].body), "{shown}");
}

fn in_stack_order(p: &x100_core::fold::ProjectState) -> Vec<x100_client::questions::Card> {
    x100_client::stack::items(p, &Default::default())
        .into_iter()
        .filter_map(|i| i.question().cloned())
        .collect()
}
