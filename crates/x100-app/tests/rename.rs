//! The Settings tab's view of what the project is: its name, intent and code directory, which the
//! CEO set when it set the project up, read-only but for the name, which the builder may change;
//! and at its foot, which x100 it is: the version and the build.

mod common;

use common::*;
use x100_app::settings::{Control, SettingsView};
use x100_app::tabs::Tab;
use x100_app::words::Initialization;
use x100_proto::{BUILD, VERSION};

#[test]
fn settings_show_the_project_and_the_builder_renames_it() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    click(&mut vcx, "tab-Settings");
    let main = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    let settings = vcx
        .read(|cx| main.read(cx).tab_view::<SettingsView>(Tab::Settings))
        .expect("the Settings tab");
    pump_until(&mut vcx, "the project's identity is shown", |vcx| {
        vcx.read(|cx| settings.read(cx).shown().and_then(|m| m.name.clone()))
            .is_some()
    });
    let shown = vcx.read(|cx| settings.read(cx).shown().cloned()).unwrap();
    let code = run.daemon.projects_root().join("fernleaf");
    assert_eq!(shown.name.as_deref(), Some("Fernleaf"));
    assert_eq!(shown.code_dir, Some(code.display().to_string()));
    // A new project is initialized by the chief's first `set_up_project`, and the row says so in
    // the words the terminal and MCP use.
    assert_eq!(shown.initialized, Initialization::Initialized);
    assert_eq!(shown.initialized.value(), "Initialized");
    assert!(
        bounds(&mut vcx, "initialization").is_some(),
        "the Initialization row is drawn"
    );

    // The foot of the page, under everything else, names the version and the build.
    assert_eq!(
        vcx.read(|cx| settings.read(cx).version_tag().to_string()),
        format!("x100 {VERSION} \u{b7} build {BUILD}")
    );
    assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
    let tag = bounds(&mut vcx, "version-tag").expect("the version tag is drawn");
    let delete = bounds(&mut vcx, "project-delete-open").expect("Delete is drawn");
    assert!(tag.top() >= delete.bottom(), "{tag:?} is under {delete:?}");

    assert!(
        bounds(&mut vcx, "name-set").is_none(),
        "no Set button beside fields; changes save in real time"
    );
    click(&mut vcx, "name-field");
    vcx.simulate_input(" Shop");
    // Blurring the field saves immediately without a Set button.
    click(&mut vcx, "tab-Settings");
    pump_until(&mut vcx, "the new name is everywhere", |vcx| {
        let name = vcx.read(|cx| settings.read(cx).shown().and_then(|m| m.name.clone()));
        let title = vcx.read(|cx| window.read(cx).unwrap().title().to_owned());
        name.as_deref() == Some("Fernleaf Shop") && title == "x100 \u{b7} Fernleaf Shop"
    });
    assert_eq!(
        vcx.read(|cx| settings.read(cx).outcome(Control::Name).cloned()),
        None
    );
    // Renaming moves nothing.
    let p = client.project(project).unwrap();
    assert_eq!(
        p.project().unwrap().code_dir.as_deref(),
        Some(code.as_path())
    );
    assert!(code.join(".git").exists());
}
