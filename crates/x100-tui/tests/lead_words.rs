mod common;

use common::*;
use x100_client::{Client, Options};
use x100_core::message::Route;
use x100_proto::{CreateProject, ProjectSource};
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-client/tests/data/lead_words.toml");
const BETWEEN: &str = "Looking at the pages first.";
const LAST: &str = "The footer is gone from every page.";

fn drawn_once(text: &str) -> bool {
    assert!(text.matches(LAST).count() <= 1, "drawn twice:\n{text}");
    assert!(text.matches(BETWEEN).count() <= 1, "drawn twice:\n{text}");
    text.contains(LAST) && text.contains(BETWEEN)
}

#[test]
fn what_the_lead_writes_is_drawn_once_as_it_comes_and_after_a_restart() {
    let mut run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: ProjectSource::New {
                name: "Words".into(),
            },
            settings: None,
        }))
        .expect("a project")
        .project;
    run.caught_up(project);
    let mut screen = run.tui(Remember::in_dir(None));
    screen.tui.app.open_project(project);
    run.rt
        .block_on(
            run.client
                .send_chat(project, "Is the footer gone?", vec![], None),
        )
        .expect("the message is sent");
    screen.wait_open("the words are drawn", drawn_once);
    run.settle(project);
    let said: Vec<String> = run
        .caught_up(project)
        .messages()
        .filter(|m| m.message.route == Route::LeadToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert_eq!(said, [LAST]);
    screen.wait_open("the recorded message is drawn once", drawn_once);

    run.daemon.stop_now();
    run.daemon.start_again();
    let mut options = Options::new(run.daemon.socket(), "test");
    options.startup_timeout = WAIT;
    run.client = run
        .rt
        .block_on(Client::connect(options))
        .expect("the daemon answers");
    run.caught_up(project);
    let mut again = run.tui(Remember::in_dir(None));
    again.tui.app.open_project(project);
    again.wait_open("the words are drawn once after a restart", drawn_once);
}
