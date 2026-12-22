mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext};
use x100_app::notice::Outcome;
use x100_app::platform::FileDialog;
use x100_app::settings::DaemonSettingsView;
use x100_client::Client;
use x100_client::daemon_settings::{Field, Group};
use x100_core::capacity::ByteCount;
use x100_core::settings::DaemonSettings;

fn part(field: Field, what: &str) -> &'static str {
    Box::leak(format!("daemon-{}-{what}", field.name()).into_boxed_str())
}

fn category_selector(group: Group) -> &'static str {
    match group {
        Group::Agents => "daemon-category-agents",
        Group::Windows => "daemon-category-windows",
        Group::Room => "daemon-category-room",
        Group::Scheduling => "daemon-category-scheduling",
        Group::Stuck => "daemon-category-stuck",
        Group::Sandbox => "daemon-category-sandbox",
        Group::Decision => "daemon-category-decision",
        Group::App => "daemon-category-app",
    }
}

fn settings(client: &Client) -> DaemonSettings {
    client.with_state(|s| s.daemon.settings().clone())
}

fn set(
    vcx: &mut VisualTestContext,
    view: &Entity<DaemonSettingsView>,
    field: Field,
    text: &str,
) -> Option<Outcome> {
    click(vcx, category_selector(field.group()));
    assert!(
        bounds(vcx, part(field, "set")).is_none(),
        "{field:?} should not have a Set button"
    );
    click(vcx, part(field, "field"));
    let len = vcx.read(|cx| {
        view.read(cx)
            .input(field)
            .expect("a text field")
            .read(cx)
            .text()
            .chars()
            .count()
    });
    for _ in 0..len {
        vcx.simulate_keystrokes("backspace");
    }
    vcx.simulate_input(text);
    vcx.simulate_keystrokes("enter");
    pump(vcx);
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
fn every_daemon_setting_is_shown_set_refused_and_reset_in_the_modal() {
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);
    icon_with_tip(
        &mut vcx,
        "daemon-settings-open",
        "Settings for every project",
    );
    click(&mut vcx, "daemon-settings-open");
    pump_until(&mut vcx, "the modal opens", |vcx| {
        bounds(vcx, "daemon-settings-modal").is_some()
    });
    let view = vcx
        .read(|cx| window.read(cx).unwrap().daemon_settings().cloned())
        .expect("the modal is open");

    let rows = vcx.read(|cx| view.read(cx).shown().to_vec());
    assert_eq!(rows.len(), Field::ALL.len(), "every setting has a row");
    let defaults = DaemonSettings::new_daemon();
    for group in Group::ALL {
        click(&mut vcx, category_selector(group));
        assert_eq!(vcx.read(|cx| view.read(cx).category()), group);
        for field in Field::ALL.into_iter().filter(|f| f.group() == group) {
            assert!(
                bounds(&mut vcx, part(field, "now")).is_some(),
                "{field:?} is drawn under {group:?}"
            );
            let row = rows.iter().find(|r| r.field == field).unwrap();
            assert_eq!(row.now, field.shown(&settings(&client)), "{field:?}");
            assert_eq!(row.default, field.shown(&defaults), "{field:?}");
        }
    }

    let search = vcx.read(|cx| view.read(cx).search_input().clone());
    vcx.update(|_, cx| search.update(cx, |s, cx| s.set_text("disk", cx)));
    pump(&mut vcx);
    assert!(bounds(&mut vcx, part(Field::DiskFloor, "now")).is_some());
    assert!(bounds(&mut vcx, part(Field::StallTimeout, "now")).is_none());
    icon_with_tip(&mut vcx, "daemon-search-clear", "Clear the search");
    click(&mut vcx, "daemon-search-clear");

    assert_eq!(
        shown(&mut vcx, &view, Field::StallTimeout),
        ("5m".into(), "5m".into())
    );

    assert_eq!(set(&mut vcx, &view, Field::StallTimeout, "600s"), None);
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    pump_until(&mut vcx, "the field shows the daemon's value", |vcx| {
        shown(vcx, &view, Field::StallTimeout) == ("10m".into(), "10m".into())
    });

    assert_eq!(set(&mut vcx, &view, Field::DiskFloor, "70G"), None);
    assert_eq!(settings(&client).disk_floor, ByteCount::gib(70));

    match set(&mut vcx, &view, Field::StallTimeout, "soon") {
        Some(Outcome::Failed(why)) => assert!(why.contains("not a length of time"), "{why}"),
        other => panic!("refused beside the field, not {other:?}"),
    }
    assert_eq!(settings(&client).stall_timeout, Duration::from_secs(600));
    match set(&mut vcx, &view, Field::NewWorkBelow, "40") {
        Some(Outcome::Failed(why)) => assert!(why.contains("below half a window"), "{why}"),
        other => panic!("refused beside the field, not {other:?}"),
    }
    assert_eq!(settings(&client).new_work_below, defaults.new_work_below);

    click(&mut vcx, category_selector(Group::Agents));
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

    run.cx.update(|cx| cx.set_global(FileDialog::System));
    click(&mut vcx, category_selector(Group::Room));
    assert!(
        vcx.read(|cx| view.read(cx).input(Field::ProjectsRoot).is_none()),
        "ProjectsRoot uses a folder picker, not a text input"
    );
    let picked_root = run.daemon.dir.path().join("picked-projects");
    std::fs::create_dir_all(&picked_root).unwrap();
    click(&mut vcx, "daemon-projects_root-pick");
    assert!(run.cx.did_prompt_for_paths());
    run.cx.simulate_path_prompt_response({
        let picked_root = picked_root.clone();
        move |_| Some(vec![picked_root])
    });
    pump_until(&mut vcx, "projects_root saved from picker", |_| {
        settings(&client).projects_root.as_deref() == Some(picked_root.as_path())
    });

    click(&mut vcx, category_selector(Group::Sandbox));
    assert!(
        vcx.read(|cx| view.read(cx).input(Field::SandboxPrograms).is_none()),
        "SandboxPrograms uses a path picker, not a text input"
    );
    click(&mut vcx, "daemon-sandbox_programs-add-folder");
    assert!(run.cx.did_prompt_for_paths());
    run.cx
        .simulate_path_prompt_response(|_| Some(vec![std::path::PathBuf::from("/usr/share")]));
    pump_until(&mut vcx, "sandbox program added from picker", |_| {
        settings(&client).sandbox_programs == vec![std::path::PathBuf::from("/usr/share")]
    });
    click(&mut vcx, "daemon-sandbox_programs-remove-0");
    pump_until(&mut vcx, "sandbox program removed immediately", |_| {
        settings(&client).sandbox_programs.is_empty()
    });

    click(&mut vcx, "daemon-settings-close");
    pump_until(&mut vcx, "the modal closes", |vcx| {
        bounds(vcx, "daemon-settings-modal").is_none()
    });
}

#[test]
fn running_without_a_sandbox_asks_before_it_turns_on_from_the_modal() {
    if available::skip_without_sandbox() {
        return;
    }
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);
    click(&mut vcx, "daemon-settings-open");
    let view = vcx
        .read(|cx| window.read(cx).unwrap().daemon_settings().cloned())
        .expect("the modal is open");
    let field = Field::RunWithoutSandbox;
    click(&mut vcx, category_selector(field.group()));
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
    click(&mut vcx, part(field, "switch"));
    assert_eq!(answer(&mut vcx, &view, field), None);
    assert!(!uncontained());
}

#[test]
fn stop_everything_asks_once_then_pauses_every_project_and_notifications_switch_off() {
    use x100_app::settings::Stopping;

    let mut run = Run::start();
    let client = run.client();
    let projects: Vec<_> = ["Orchard", "Meadow"]
        .into_iter()
        .map(|name| {
            run.rt
                .block_on(client.request(x100_proto::CreateProject {
                    source: x100_proto::ProjectSource::New { name: name.into() },
                    settings: None,
                }))
                .expect("a project")
                .project
        })
        .collect();
    let paused = |client: &Client| {
        client.with_state(|s| {
            projects
                .iter()
                .filter(|p| s.projects.get(p).is_some_and(|p| p.is_paused()))
                .count()
        })
    };
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);
    click(&mut vcx, "daemon-settings-open");
    let view = vcx
        .read(|cx| window.read(cx).unwrap().daemon_settings().cloned())
        .expect("the modal is open");

    let field = Field::DesktopNotifications;
    assert!(settings(&client).desktop_notifications);
    click(&mut vcx, category_selector(field.group()));
    click(&mut vcx, part(field, "switch"));
    assert_eq!(answer(&mut vcx, &view, field), None);
    assert!(!settings(&client).desktop_notifications);

    click(&mut vcx, category_selector(Group::Agents));
    click(&mut vcx, "stop-everything");
    assert_eq!(
        vcx.read(|cx| view.read(cx).stopping().clone()),
        Stopping::Confirming
    );
    pump(&mut vcx);
    assert_eq!(paused(&client), 0, "one click stops nothing");
    click(&mut vcx, "stop-everything");
    pump_until(&mut vcx, "every project is paused", |_| {
        paused(&client) == projects.len()
    });
    pump_until(&mut vcx, "the request has an answer", |vcx| {
        vcx.read(|cx| view.read(cx).stopping().clone()) == Stopping::Idle
    });
}
