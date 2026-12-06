//! A file attached in the terminal's chat (Ctrl-A) reaches the chief by its id, so the chief can
//! pass it on (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP). The chief's model sends back what its turn was
//! given, whole, so what is checked is what the chief read.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::message::Route;
use x100_tui::remember::Remember;

const ECHO: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder" }
repeat = true
steps = [{ call = { message = { to = "builder", body = "{{input}}", attachments = [] } } }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[test]
fn a_file_attached_in_the_terminal_reaches_the_chief_with_its_id() {
    let run = Run::scripted(ECHO, &[]);
    run.long_waits();
    let mut screen = run.tui(Remember::in_dir(
        run.daemon.socket().parent().map(Into::into),
    ));
    screen.press(KeyCode::Enter);
    screen.type_text("Attachment test");
    screen.press(KeyCode::Enter);
    screen.wait_for("the project is open on its chat", |s| {
        s.contains("Ctrl-A attaches")
    });

    let plan = run.daemon.dir.path().join("plan.txt");
    std::fs::write(&plan, "The plan.\n").unwrap();
    screen.ctrl('a');
    screen.type_text(&plan.display().to_string());
    screen.press(KeyCode::Enter);
    screen.wait_for("the file is attached", |s| s.contains("Attached plan.txt"));
    screen.type_text("Read the plan");
    screen.press(KeyCode::Enter);

    let project = screen.tui.app.project_ui().expect("a project is open").id;
    let (file, echoed) = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let file = p.files().find(|f| f.file.name == "plan.txt")?.file.id;
            let echoed = p
                .messages()
                .filter(|m| m.message.route == Route::CeoToBuilder)
                .find(|m| m.message.body.contains("\nRead the plan"))?;
            Some((file, echoed.message.body.clone()))
        }))
        .expect("the chief echoes the message with the file");
    assert!(
        echoed.contains(&format!("Read the plan\nAttached: {file} (plan.txt)")),
        "the chief's message item names the file by its id: {echoed}"
    );
}
