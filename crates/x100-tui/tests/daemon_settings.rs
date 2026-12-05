//! Settings for every project in the terminal, against a real daemon on the fake clock. Ctrl-G
//! opens the page from the first message's box, with no project at all, and it shows every setting
//! `daemon.set_setting` takes with its value and default. A value typed at Enter reaches the
//! daemon, and the row then shows what the daemon holds, not what was typed; a value the interface
//! cannot read and one the daemon refuses are each said under their row with nothing changed; `d`
//! puts a setting back; running without a sandbox asks first; and Esc goes back.
//!
//! What the screen says is compared with what the client holds, which is what the daemon wrote.

mod common;

use std::time::Duration;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_client::Client;
use x100_client::daemon_settings::Field;
use x100_core::capacity::ByteCount;
use x100_core::settings::DaemonSettings;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

fn settings(client: &Client) -> DaemonSettings {
    client.with_state(|s| s.daemon.settings().clone())
}

/// The row of `field` as the screen shows it.
fn row(text: &str, field: Field) -> String {
    text.lines()
        .find(|l| {
            l.trim_start()
                .strip_prefix(field.label())
                .is_some_and(|rest| rest.starts_with("  "))
        })
        .unwrap_or_else(|| panic!("{field:?} is shown:\n{text}"))
        .to_owned()
}

/// The row of `field` without the default it ends with, which for this setting is "default Off"
/// whatever the value is.
fn value(text: &str, field: Field) -> String {
    let row = row(text, field);
    row.split("default").next().unwrap_or_default().to_owned()
}

/// Types a new value for `field` at its prompt, in place of the one it is filled with.
fn answer(screen: &mut Screen, field: Field, text: &str) {
    assert!(screen.select(&Target::DaemonSetting(field)), "{field:?}");
    screen.press(KeyCode::Enter);
    for _ in 0..40 {
        screen.press(KeyCode::Backspace);
    }
    screen.type_text(text);
    screen.press(KeyCode::Enter);
}

#[test]
fn every_daemon_setting_is_shown_set_refused_and_reset_on_its_own_page() {
    let run = Run::start();
    let client = run.client.clone();
    let defaults = DaemonSettings::default();
    let mut screen = run.tui_sized(Remember::none(), 160, 200);
    assert!(
        screen
            .text()
            .contains("Tell the chief what you want to build")
    );
    screen.ctrl('g');
    let text = screen.text();
    assert!(text.contains("x100 · Settings for every project"), "{text}");
    for field in Field::ALL {
        let line = row(&text, field);
        assert!(line.contains(&field.shown(&defaults)), "{line}");
    }
    assert!(row(&text, Field::StallTimeout).contains("the default"));

    // 600 seconds is ten minutes, which the daemon holds and the row then says its own way.
    answer(&mut screen, Field::StallTimeout, "600s");
    screen.wait_for("the row shows the daemon's value", |t| {
        row(t, Field::StallTimeout).contains("10m")
    });
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    let line = row(&screen.text(), Field::StallTimeout);
    assert!(
        !line.contains("600s") && line.contains("default 5m"),
        "{line}"
    );

    answer(&mut screen, Field::DiskFloor, "70G");
    screen.wait_for("the disk floor is taken", |t| {
        row(t, Field::DiskFloor).contains("70G")
    });
    assert_eq!(settings(&client).disk_floor, ByteCount::gib(70));

    // Refused here: nothing is sent, and why shows under the row.
    answer(&mut screen, Field::StallTimeout, "soon");
    let text = screen.text();
    assert!(text.contains("! “soon” is not a length of time"), "{text}");
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    // Refused by the daemon, in its words.
    answer(&mut screen, Field::NewWorkBelow, "40");
    screen.wait_for("the daemon's refusal shows", |t| {
        t.contains("! a usage threshold below half a window")
    });
    assert_eq!(settings(&client).new_work_below, defaults.new_work_below);

    assert!(screen.select(&Target::DaemonSetting(Field::StallTimeout)));
    screen.press(KeyCode::Char('d'));
    screen.wait_for("the default is back", |t| {
        row(t, Field::StallTimeout).contains("the default")
    });
    assert_eq!(settings(&client).stall_timeout, defaults.stall_timeout);

    screen.press(KeyCode::Esc);
    assert!(
        screen
            .text()
            .contains("Tell the chief what you want to build"),
        "back where it was"
    );
}

#[test]
fn running_without_a_sandbox_asks_before_it_turns_on_from_the_page() {
    // Where no sandbox can be made, these tests' daemon already runs drivers without one.
    if available::skip_without_sandbox() {
        return;
    }
    let run = Run::start();
    let client = run.client.clone();
    let mut screen = run.tui_sized(Remember::none(), 160, 200);
    screen.ctrl('g');
    let field = Field::RunWithoutSandbox;
    assert!(screen.select(&Target::DaemonSetting(field)));
    screen.press(KeyCode::Enter);
    let text = screen.text();
    assert!(
        text.contains("Run every driver as you, with no sandbox?"),
        "{text}"
    );
    screen.type_text("n");
    screen.press(KeyCode::Enter);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!settings(&client).run_without_sandbox, "no is no");

    screen.press(KeyCode::Enter);
    screen.type_text("y");
    screen.press(KeyCode::Enter);
    screen.wait_for("the row says it is on", |t| value(t, field).contains("On"));
    assert!(settings(&client).run_without_sandbox);
    // Off needs no question.
    screen.press(KeyCode::Enter);
    screen.wait_for("the row says it is off", |t| {
        value(t, field).contains("Off")
    });
    assert!(!settings(&client).run_without_sandbox);
}
