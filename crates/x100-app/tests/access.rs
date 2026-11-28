//! R16 in the desktop app, against a real daemon on the fake harness and without a display: the
//! `@` picker chooses a folder for the first message of a new project, which grants it as the
//! message arrives, so the chief reads and writes in it in its turn on the message; typing `@`
//! opens the same picker; Settings lists the grant, and Take back removes it.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::chat::{Composer, PickFrom};
use x100_app::settings::SettingsView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_core::access::{Access, Given};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "PICKED" }
repeat = true
steps = [
  { run = "cat %ALBUM%/inside.txt > %ALBUM%/seen-by-the-chief.txt; echo chief >> %ALBUM%/seen-by-the-chief.txt" },
  { call = { message = { to = "builder", body = "picked", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

fn composer(window: WindowHandle<Shell>, vcx: &VisualTestContext) -> Entity<Composer> {
    vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .start()
            .expect("the start of a new project")
            .read(cx)
            .composer()
            .clone()
    })
}

fn typed(composer: &Entity<Composer>, vcx: &VisualTestContext) -> String {
    vcx.read(|cx| composer.read(cx).input_text(cx))
}

#[test]
fn a_folder_picked_with_at_is_the_chiefs_in_its_first_turn_and_taken_back_from_settings() {
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let album = outside.path().join("album");
    std::fs::create_dir_all(album.join("inner")).unwrap();
    std::fs::write(album.join("inside.txt"), "in the album\n").unwrap();
    let album = album.canonicalize().unwrap();
    let mut run = Run::scripted(&SCRIPT.replace("%ALBUM%", &album.display().to_string()));
    let client = run.client();
    run.cx
        .update(|cx| cx.set_global(PickFrom(outside.path().to_path_buf())));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the message box is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    let composer = composer(window, &vcx);

    // Empty composer hides the Send button and has no "@" button.
    assert!(
        bounds(&mut vcx, "send").is_none(),
        "Send is hidden while empty"
    );
    assert!(bounds(&mut vcx, "name-path").is_none(), "no @ button");

    // Typing @ as a word of its own opens the picker above the input without displacing it;
    // × closes it.
    let input_before = bounds(&mut vcx, "composer-input").expect("composer input");
    click(&mut vcx, "composer-input");
    vcx.simulate_input("look @");
    pump_until(&mut vcx, "the picker opens", |vcx| {
        bounds(vcx, "picker").is_some()
    });
    assert!(
        bounds(&mut vcx, "send").is_some(),
        "Send shows once there is text"
    );
    let picker_bounds = bounds(&mut vcx, "picker").expect("picker drawn");
    let input_after = bounds(&mut vcx, "composer-input").expect("composer input");
    assert!(
        picker_bounds.bottom() <= input_after.top(),
        "picker floats above composer input: {picker_bounds:?} vs {input_after:?}"
    );
    assert_eq!(
        input_before, input_after,
        "opening the picker does not displace the composer input"
    );
    click(&mut vcx, "picker-close");
    pump_until(&mut vcx, "the picker closes", |vcx| {
        bounds(vcx, "picker").is_none()
    });
    assert_eq!(
        typed(&composer, &vcx),
        "look @",
        "closing it changes nothing"
    );
    vcx.update(|_, cx| composer.update(cx, |c, cx| c.set_text("", cx)));
    pump(&mut vcx);
    assert!(
        bounds(&mut vcx, "send").is_none(),
        "Send hides again once cleared"
    );

    // Typing @ opens it where the test says, listing that folder; a folder opens on a click,
    // and "Choose this folder" names it.
    click(&mut vcx, "composer-input");
    vcx.simulate_input("@");
    pump_until(&mut vcx, "the picker lists its folder", |vcx| {
        bounds(vcx, "pick-entry-0").is_some()
    });
    let picker = vcx.read(|cx| composer.read(cx).picker().cloned().expect("a picker"));
    assert_eq!(
        vcx.read(|cx| picker.read(cx).dir().to_path_buf()),
        outside.path()
    );
    click(&mut vcx, "pick-entry-0");
    pump_until(&mut vcx, "the album opens", |vcx| {
        vcx.read(|cx| picker.read(cx).dir() == album.as_path())
    });
    let names: Vec<String> = vcx.read(|cx| {
        picker
            .read(cx)
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .collect()
    });
    assert_eq!(names, ["inner", "inside.txt"], "folders first");
    click(&mut vcx, "pick-folder");
    pump_until(&mut vcx, "the picker closes on a choice", |vcx| {
        bounds(vcx, "picker").is_none()
    });
    assert_eq!(typed(&composer, &vcx), format!("@{} ", album.display()));

    click(&mut vcx, "composer-input");
    vcx.simulate_input("PICKED");
    vcx.simulate_keystrokes("enter");
    let project = pump_for(&mut vcx, &client, ("the chief answers", WAIT), |s| {
        s.projects.iter().find_map(|(id, p)| {
            p.messages()
                .any(|m| m.message.body == "picked")
                .then_some(*id)
        })
    });
    let granted: Vec<(PathBuf, Access, bool)> = client
        .project(project)
        .unwrap()
        .grants()
        .map(|g| {
            let mention = matches!(g.grant.given, Given::Mention { .. });
            (g.grant.path.clone(), g.grant.access, mention)
        })
        .collect();
    assert_eq!(granted, vec![(album.clone(), Access::ReadWrite, true)]);
    assert_eq!(
        std::fs::read_to_string(album.join("seen-by-the-chief.txt")).unwrap(),
        "in the album\nchief\n",
        "the chief read and wrote the folder in its turn on the message"
    );

    // Settings lists it with how it was given, and Take back takes it away.
    pump_until(&mut vcx, "the project's tabs are drawn", |vcx| {
        bounds(vcx, "tab-Settings").is_some()
    });
    click(&mut vcx, "tab-Settings");
    let main: Entity<MainPanel> = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    let settings: Entity<SettingsView> = vcx
        .read(|cx| main.read(cx).tab_view::<SettingsView>(Tab::Settings))
        .expect("the tab's view");
    let part = vcx.read(|cx| settings.read(cx).access().clone());
    let lines = vcx.read(|cx| part.read(cx).lines().to_vec());
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].path, album);
    assert!(
        lines[0]
            .detail
            .starts_with("A folder, read-write, named with @ in a message, "),
        "{}",
        lines[0].detail
    );
    pump_until(&mut vcx, "Take back is drawn", |vcx| {
        bounds(vcx, "take-back-0").is_some()
    });
    click(&mut vcx, "take-back-0");
    pump_for(&mut vcx, &client, ("the grant is taken back", WAIT), |s| {
        s.projects
            .get(&project)?
            .grants()
            .next()
            .is_none()
            .then_some(())
    });
    pump_until(&mut vcx, "the list is empty", |vcx| {
        vcx.read(|cx| part.read(cx).lines().is_empty())
    });
    assert!(Path::new(&album).exists(), "taking back deletes nothing");
}

const SPACED: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "PICKED" }
repeat = true
steps = [
  { run = "cat '%DIR%/inside.txt' > '%DIR%/seen-by-the-chief.txt'" },
  { call = { message = { to = "builder", body = "picked", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[test]
fn a_folder_with_a_space_picked_with_at_is_written_in_quotes_and_granted_as_chosen() {
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let out = outside.path().canonicalize().unwrap();
    let spaced = out.join("my dir");
    std::fs::create_dir_all(&spaced).unwrap();
    std::fs::write(spaced.join("inside.txt"), "in my dir\n").unwrap();
    std::fs::create_dir_all(out.join("my")).unwrap();
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let mut run = Run::scripted_with(
        &SPACED.replace("%DIR%", &spaced.display().to_string()),
        &[("HOME", home.path().display().to_string())],
    );
    let client = run.client();
    run.cx.update(|cx| cx.set_global(PickFrom(out.clone())));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the message box is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    let composer = composer(window, &vcx);

    click(&mut vcx, "composer-input");
    vcx.simulate_input("@");
    pump_until(&mut vcx, "the picker lists its folder", |vcx| {
        bounds(vcx, "pick-entry-1").is_some()
    });
    let picker = vcx.read(|cx| composer.read(cx).picker().cloned().expect("a picker"));
    click(&mut vcx, "pick-entry-1");
    pump_until(&mut vcx, "my dir opens", |vcx| {
        vcx.read(|cx| picker.read(cx).dir() == spaced.as_path())
    });
    click(&mut vcx, "pick-folder");
    pump_until(&mut vcx, "the picker closes on a choice", |vcx| {
        bounds(vcx, "picker").is_none()
    });
    let written = typed(&composer, &vcx);
    assert_eq!(written, format!("@\"{}\" ", spaced.display()));
    let named: Vec<String> = x100_core::access::mentions(&written)
        .into_iter()
        .map(|m| m.path)
        .collect();
    assert_eq!(
        named,
        [spaced.display().to_string()],
        "it reads back as the folder chosen"
    );

    click(&mut vcx, "composer-input");
    vcx.simulate_input("PICKED");
    vcx.simulate_keystrokes("enter");
    let project = pump_for(&mut vcx, &client, ("the chief answers", WAIT), |s| {
        s.projects.iter().find_map(|(id, p)| {
            p.messages()
                .any(|m| m.message.body == "picked")
                .then_some(*id)
        })
    });
    let granted: Vec<PathBuf> = client
        .project(project)
        .unwrap()
        .grants()
        .map(|g| g.grant.path.clone())
        .collect();
    assert_eq!(
        granted,
        vec![spaced.clone()],
        "and not {}",
        out.join("my").display()
    );
    assert_eq!(
        std::fs::read_to_string(spaced.join("seen-by-the-chief.txt")).unwrap(),
        "in my dir\n"
    );
}
