//! The terminal's Settings say whether the project is initialized, in the words the app and MCP
//! use: not set up before the chief names it, then initialized by its first `set_up_project`,
//! since a new project needs nothing else before its team.

mod common;

use common::*;
use x100_client::words::Initialization;
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

/// The Settings line that names the state, as drawn.
fn initialization_line(text: &str) -> Option<String> {
    text.lines()
        .find(|l| l.trim_start().starts_with("Initialization"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[test]
fn settings_say_the_project_is_not_set_up_and_then_initialized() {
    let run = Run::start();
    let project = run.fernleaf_project();
    let mut screen = run.tui_sized(Remember::none(), 200, 200);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);

    let before = format!(
        "Initialization {} {}",
        Initialization::NotSetUp.value(),
        Initialization::NotSetUp.meaning()
    );
    let text = screen.wait_for(&run.rt, "Settings say it is not set up", |t| {
        initialization_line(t).is_some_and(|l| l.contains(&before))
    });
    assert!(
        initialization_line(&text).is_some_and(|l| l.contains("Not set up")),
        "{text}"
    );

    run.rt
        .block_on(run.client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    let after = format!(
        "Initialization {} {}",
        Initialization::Initialized.value(),
        Initialization::Initialized.meaning()
    );
    let text = screen.wait_for(&run.rt, "Settings say it is initialized", |t| {
        initialization_line(t).is_some_and(|l| l.contains(&after))
    });
    assert!(
        !initialization_line(&text).is_some_and(|l| l.contains("Not ")),
        "{text}"
    );
}
