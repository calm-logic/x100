mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use common::*;
use x100_client::{Client, Options};

#[test]
fn the_app_shows_before_the_daemon_answers_and_fills_in_when_it_does() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    drop(client);
    run.daemon.stop();

    let mut options = Options::new(run.daemon.socket(), "x100-app");
    options.startup_timeout = WAIT;
    let (client, ready) = {
        let _inside = run.rt.enter();
        Client::start(options)
    };
    let failed = Rc::new(Cell::new(false));
    let window = run
        .cx
        .update(|cx| x100_app::open_main(cx, client, ready, Arc::new(|_, _| {}), failed.clone()))
        .expect("a window");
    let mut vcx = gpui::VisualTestContext::from_window(window.into(), &run.cx);
    pump(&mut vcx);

    let says = |vcx: &mut gpui::VisualTestContext| {
        vcx.read(|cx| window.read(cx).unwrap().says(cx))
            .map(|s| s.to_string())
    };
    assert_eq!(says(&mut vcx).as_deref(), Some("Connecting to the daemon…"));
    assert!(
        bounds(&mut vcx, "sidebar-panel").is_some(),
        "the sidebar is drawn"
    );
    assert!(
        bounds(&mut vcx, "instead-of-projects").is_some(),
        "the main area says it is connecting"
    );
    let selected = |vcx: &mut gpui::VisualTestContext| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected())
    };
    assert_eq!(selected(&mut vcx), None);

    run.daemon.restart(START);
    pump_until(&mut vcx, "the daemon's projects fill in", |vcx| {
        says(vcx).is_none()
    });
    assert_eq!(selected(&mut vcx), Some(project), "it opens on the project");
    assert!(bounds(&mut vcx, "instead-of-projects").is_none());
    assert!(!failed.get());
}

#[test]
fn the_source_picker_filters_and_explains_setup_before_opening_a_project() {
    let mut run = Run::start();
    let client = run.client();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "sources appear", |vcx| {
        bounds(vcx, "project-picker").is_some()
    });
    for source in [
        "project-source-New project",
        "project-source-Local folder",
        "project-source-Repository",
    ] {
        assert!(bounds(&mut vcx, source).is_some());
    }
    click(&mut vcx, "project-source-New project");
    for visible in ["picker-back", "project-picker-input"] {
        assert!(bounds(&mut vcx, visible).is_some());
    }
    for hidden in [
        "project-picker-heading",
        "project-picker-shortcuts",
        "project-picker-sources",
    ] {
        assert!(bounds(&mut vcx, hidden).is_none());
    }
    click(&mut vcx, "picker-back");
    assert!(bounds(&mut vcx, "project-picker-shortcuts").is_some());
    vcx.simulate_input("repos");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-New project").is_none());
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-GitHub").is_some());
    click(&mut vcx, "project-source-GitLab");
    assert!(bounds(&mut vcx, "project-picker-error").is_some());
    vcx.simulate_keystrokes("backspace");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-Local folder").is_some());
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-picker").is_none());
    click(&mut vcx, "new-project");
    new_from_picker(&mut vcx, "Arrival");
    assert!(client.with_state(|s| {
        s.projects
            .values()
            .any(|p| p.project().map(|p| p.name()) == Some("Arrival") && p.leases().count() == 0)
    }));
}

#[test]
fn tab_reaches_a_control_from_the_background_before_the_first_message() {
    let mut run = Run::start();
    let client = run.client();
    let (_, mut vcx) = run.open(client);
    new_from_picker(&mut vcx, "Before the first message");
    assert!(bounds(&mut vcx, "tab-strip").is_none());
    vcx.simulate_click(
        gpui::point(gpui::px(400.), gpui::px(180.)),
        gpui::Modifiers::none(),
    );
    pump(&mut vcx);
    let before = vcx.update(|window, cx| window.focused(cx));
    vcx.simulate_keystrokes("tab");
    pump(&mut vcx);
    let after = vcx.update(|window, cx| window.focused(cx));
    assert!(after.is_some() && after != before);
}
