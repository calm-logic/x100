//! Creating a project, chatting, and reopening the saved project and tab.

mod common;

use common::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use x100_tui::app::{Tab, Where};
use x100_tui::remember::Remember;

fn type_brief(screen: &mut Screen) {
    screen.type_text("Launch Fernleaf");
    screen.ctrl('j');
    screen.type_text("A landing page for Fernleaf, a plant shop, with a waitlist.");
}

#[test]
fn creation_opens_a_ready_project_and_the_next_run_reopens_it() {
    let run = Run::start();
    run.long_waits();
    let remember = || Remember::in_dir(run.daemon.socket().parent().map(Into::into));

    let mut first = run.tui(remember());
    let text = first.text();
    assert!(matches!(first.tui.app.at, Where::New), "{text}");
    assert!(text.contains("Sources"), "{text}");
    for row in ["New project", "Local folder", "Repository"] {
        assert!(text.contains(row));
    }
    capture("project-sources", &text);
    first.type_text("repos");
    assert!(!first.text().contains("Local folder"));
    first.press(KeyCode::Enter);
    let providers = first.text();
    assert!(
        providers.contains("GitHub")
            && providers.contains("GitLab")
            && providers.contains("Setup Required")
    );
    capture("project-providers", &providers);
    first.press(KeyCode::Down);
    first.press(KeyCode::Enter);
    assert!(first.text().contains("glab auth login"));
    first.press(KeyCode::Backspace);
    first.press(KeyCode::Esc);
    assert!(matches!(first.tui.app.at, Where::Projects));
    first.press(KeyCode::Char('n'));
    first.press(KeyCode::Enter);
    first.type_text("Fernleaf");
    first.ctrl('u');
    first
        .tui
        .app
        .key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    assert_eq!(first.tui.app.picker.text, "Fernleaf");
    first.press(KeyCode::Enter);
    first.wait_for("ready project", |s| s.contains("x100 · Fernleaf"));
    let id = first.tui.app.project_ui().unwrap().id;
    assert_eq!(run.client.project(id).unwrap().drivers().count(), 0);
    type_brief(&mut first);
    first.press(KeyCode::Enter);
    let text = first.wait_for("the project is open on its chat", |s| {
        s.contains("x100 · Fernleaf") && s.contains("Fernleaf it is")
    });
    assert!(text.contains("You    Launch Fernleaf"), "{text}");
    let project = first.tui.app.project_ui().expect("a project is open").id;
    run.settle(project);
    assert_eq!(run.client.state().projects.len(), 1);
    // Leave on another tab: the next run opens there.
    first.press(KeyCode::Tab);
    first.press(KeyCode::Char('6'));
    assert_eq!(first.tui.app.project_ui().unwrap().tab, Tab::Budget);
    drop(first);

    let mut second = run.tui(remember());
    let text = second.wait_for("the same project", |s| s.contains("x100 · Fernleaf"));
    let ui = second.tui.app.project_ui().expect("it opens on a project");
    assert_eq!((ui.id, ui.tab), (project, Tab::Budget), "{text}");
    assert!(text.contains("spent of this project's"), "{text}");

    // The list shows it with its agent count, and Enter opens it again on the chat.
    second.press(KeyCode::Char('p'));
    let text = second.text();
    let agents = run.client.project(project).unwrap().agent_count();
    let line = text
        .lines()
        .find(|l| l.contains("Fernleaf"))
        .expect("listed");
    assert!(line.contains(&x100_client::words::agents(agents)), "{line}");
    second.press(KeyCode::Enter);
    assert_eq!(second.tui.app.project_ui().unwrap().tab, Tab::Chat);

    // The project list can open the source picker again.
    second.ctrl('o');
    second.press(KeyCode::Char('n'));
    assert!(second.text().contains("Sources"));
}

#[test]
fn a_project_can_start_on_an_existing_folder() {
    let run = Run::start();
    run.long_waits();
    let folder = run.daemon.dir.path().join("existing");
    std::fs::create_dir_all(&folder).unwrap();
    let mut screen = run.tui(Remember::none());
    screen.press(KeyCode::Down);
    screen.press(KeyCode::Enter);
    assert!(screen.text().contains("Absolute folder path"));
    screen.type_text(folder.with_file_name("exis").to_str().unwrap());
    screen.press(KeyCode::Tab);
    assert!(screen.tui.app.picker.text.ends_with("existing/"));
    screen.press(KeyCode::Enter);
    screen.wait_for("the project is open", |s| s.contains("1 Chat"));
    let project = screen.tui.app.project_ui().unwrap().id;
    let state = run.caught_up(project);
    assert_eq!(
        state.project().unwrap().code_dir.as_deref(),
        Some(folder.as_path())
    );
}
