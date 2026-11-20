//! Settings for every project in the desktop app, against a real daemon on the fake clock and
//! without a display. Opened from the sidebar with no project at all, the page shows every setting
//! `daemon.set_setting` takes with its value and default. A value typed in a field reaches the
//! daemon and the field then shows what the daemon holds, not what was typed; a value the app
//! cannot read and one the daemon refuses are each refused beside the field with nothing changed;
//! Default puts a setting back; and running without a sandbox asks before it turns on.

mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext};
use x100_app::notice::Outcome;
use x100_app::settings::DaemonSettingsView;
use x100_client::Client;
use x100_client::daemon_settings::Field;
use x100_core::capacity::ByteCount;
use x100_core::settings::DaemonSettings;

/// A selector for one of a field's parts, as the page draws it.
fn part(field: Field, what: &str) -> &'static str {
    Box::leak(format!("daemon-{}-{what}", field.name()).into_boxed_str())
}

fn settings(client: &Client) -> DaemonSettings {
    client.with_state(|s| s.daemon.settings().clone())
}

/// Types `text` in `field`'s field, presses Set and waits for the answer.
fn set(
    vcx: &mut VisualTestContext,
    view: &Entity<DaemonSettingsView>,
    field: Field,
    text: &str,
) -> Option<Outcome> {
    let input = vcx.read(|cx| view.read(cx).input(field).cloned().expect("a field"));
    vcx.update(|_, cx| input.update(cx, |f, cx| f.set_text(text, cx)));
    click(vcx, part(field, "set"));
    answer(vcx, view, field)
}

fn answer(
    vcx: &mut VisualTestContext,
    view: &Entity<DaemonSettingsView>,
    field: Field,
) -> Option<Outcome> {
    pump_until(vcx, "the request has an answer", |vcx| {
        vcx.read(|cx| view.read(cx).outcome(field).cloned()) != Some(Outcome::Working)
    });
    vcx.read(|cx| view.read(cx).outcome(field).cloned())
}

/// What the page shows of `field`: its field's text, and its value as the row says it.
fn shown(
    vcx: &mut VisualTestContext,
    view: &Entity<DaemonSettingsView>,
    field: Field,
) -> (String, String) {
    vcx.read(|cx| {
        let v = view.read(cx);
        let row = v.shown().iter().find(|r| r.field == field).expect("a row");
        let typed = v.input(field).map(|i| i.read(cx).text().to_owned());
        (typed.unwrap_or_default(), row.now.clone())
    })
}

#[test]
fn every_daemon_setting_is_shown_set_refused_and_reset_on_its_own_page() {
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    click(&mut vcx, "daemon-settings-open");
    let view = vcx
        .read(|cx| window.read(cx).unwrap().daemon_settings().cloned())
        .expect("the page is open");

    let rows = vcx.read(|cx| view.read(cx).shown().to_vec());
    assert_eq!(rows.len(), Field::ALL.len(), "every setting has a row");
    let defaults = DaemonSettings::default();
    for field in Field::ALL {
        assert!(
            bounds(&mut vcx, part(field, "now")).is_some(),
            "{field:?} is drawn"
        );
        let row = rows.iter().find(|r| r.field == field).unwrap();
        assert_eq!(row.now, field.shown(&settings(&client)), "{field:?}");
        assert_eq!(row.default, field.shown(&defaults), "{field:?}");
    }
    assert_eq!(
        shown(&mut vcx, &view, Field::StallTimeout),
        ("5m".into(), "5m".into())
    );

    // 600 seconds is ten minutes, which the daemon holds and the field then says its own way.
    assert_eq!(set(&mut vcx, &view, Field::StallTimeout, "600s"), None);
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    pump_until(&mut vcx, "the field shows the daemon's value", |vcx| {
        shown(vcx, &view, Field::StallTimeout) == ("10m".into(), "10m".into())
    });

    assert_eq!(set(&mut vcx, &view, Field::DiskFloor, "70G"), None);
    assert_eq!(settings(&client).disk_floor, ByteCount::gib(70));

    // Refused by the app: nothing is sent.
    match set(&mut vcx, &view, Field::StallTimeout, "soon") {
        Some(Outcome::Failed(why)) => assert!(why.contains("not a length of time"), "{why}"),
        other => panic!("refused beside the field, not {other:?}"),
    }
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    // Refused by the daemon: its own words, beside the field.
    match set(&mut vcx, &view, Field::NewWorkBelow, "40") {
        Some(Outcome::Failed(why)) => assert!(why.contains("below half a window"), "{why}"),
        other => panic!("refused beside the field, not {other:?}"),
    }
    assert_eq!(settings(&client).new_work_below, defaults.new_work_below);

    click(&mut vcx, part(Field::StallTimeout, "default"));
    assert_eq!(answer(&mut vcx, &view, Field::StallTimeout), None);
    assert_eq!(settings(&client).stall_timeout, defaults.stall_timeout);
    pump_until(&mut vcx, "the field shows the default", |vcx| {
        shown(vcx, &view, Field::StallTimeout) == ("5m".into(), "5m".into())
    });
    assert!(
        bounds(&mut vcx, part(Field::StallTimeout, "default")).is_none(),
        "a setting at its default offers no Default"
    );
}

#[test]
fn running_without_a_sandbox_asks_before_it_turns_on_from_the_page() {
    // Where no sandbox can be made, these tests' daemon already runs drivers without one.
    if available::skip_without_sandbox() {
        return;
    }
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    click(&mut vcx, "daemon-settings-open");
    let view = vcx
        .read(|cx| window.read(cx).unwrap().daemon_settings().cloned())
        .expect("the page is open");
    let field = Field::RunWithoutSandbox;
    let uncontained = || settings(&client).run_without_sandbox;

    click(&mut vcx, part(field, "switch"));
    assert_eq!(vcx.read(|cx| view.read(cx).asking()), Some(field));
    pump(&mut vcx);
    assert!(!uncontained(), "nothing changes until the builder says so");
    click(&mut vcx, part(field, "keep"));
    assert_eq!(vcx.read(|cx| view.read(cx).asking()), None);
    assert!(!uncontained());

    click(&mut vcx, part(field, "switch"));
    click(&mut vcx, part(field, "confirm"));
    assert_eq!(answer(&mut vcx, &view, field), None);
    assert!(uncontained());
    pump_until(&mut vcx, "the row says it is on", |vcx| {
        shown(vcx, &view, field).1 == "On"
    });
    // Off needs no question.
    click(&mut vcx, part(field, "switch"));
    assert_eq!(answer(&mut vcx, &view, field), None);
    assert!(!uncontained());
}
