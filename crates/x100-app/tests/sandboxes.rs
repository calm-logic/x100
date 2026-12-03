//! The project's sandboxes in the desktop app's Settings (R12), against a real daemon on the fake
//! harness and without a display: paths are chosen via the folder/file picker (not a naked text
//! input) and save in real time without a Set button; `~/.cargo` whole is refused for the registry
//! token it holds, a size the app cannot read is refused before the daemon is asked, and the
//! toolchain's parts with their variables and a build room are taken and shown again.

mod common;

use std::path::PathBuf;

use common::*;
use gpui::{Entity, VisualTestContext};
use x100_app::notice::Outcome;
use x100_app::platform::FileDialog;
use x100_app::settings::{SandboxesPart, SettingsView};
use x100_app::tabs::{MainPanel, Tab};
use x100_core::action::AskMeAbout;
use x100_core::capacity::ByteCount;
use x100_core::harness::HarnessKind;
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;
use x100_proto::CreateProject;

const CLIMB: &str = include_str!("../screenshots/climb.toml");

fn wait_answer(vcx: &mut VisualTestContext, part: &Entity<SandboxesPart>) -> Option<Outcome> {
    pump_until(vcx, "sandbox change has an answer", |vcx| {
        vcx.read(|cx| part.read(cx).outcome().cloned()) != Some(Outcome::Working)
    });
    vcx.read(|cx| part.read(cx).outcome().cloned())
}

#[test]
fn the_toolchain_is_shown_to_the_projects_sandboxes_from_settings_and_cargo_whole_is_refused() {
    let mut run = Run::scripted(CLIMB);
    let client = run.client();
    let project = run.rt.block_on(async {
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-climb".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the climb's harness")
        });
        let settings = Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            lab_share: Percent::new(10).unwrap(),
            review: Default::default(),
            sandbox: Default::default(),
            trial_before_commit: false,
            remote_repo: false,
            after_merge: None,
            reflection: Default::default(),
            allowed: [harness].into(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings),
            })
            .await
            .expect("the project is created")
            .project;
        client
            .send_chat(
                project,
                "Climb\nRaise the number in score.txt.",
                vec![],
                None,
            )
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                s.projects
                    .get(&project)?
                    .project()?
                    .code_dir
                    .is_some()
                    .then_some(())
            })
            .await
            .expect("the chief sets the project up");
        project
    });
    run.settle(&client, project);
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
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
    let part = vcx.read(|cx| settings.read(cx).sandboxes().clone());
    let sandbox = || {
        client
            .project(project)
            .and_then(|p| Some(p.project()?.settings.sandbox.clone()))
            .unwrap()
    };

    assert!(
        bounds(&mut vcx, "sandbox-set").is_none(),
        "no Set button; sandbox settings save in real time"
    );

    // Picking `~/.cargo` whole through the folder picker is refused immediately for its credentials.
    let home = std::env::var("HOME").expect("a home");
    let cargo_home = PathBuf::from(format!("{home}/.cargo"));
    click(&mut vcx, "sandbox-show-add-folder");
    assert!(run.cx.did_prompt_for_paths());
    run.cx.simulate_path_prompt_response({
        let cargo_home = cargo_home.clone();
        move |_| Some(vec![cargo_home])
    });
    pump(&mut vcx);
    match wait_answer(&mut vcx, &part) {
        Some(Outcome::Failed(why)) => assert!(why.contains("credentials"), "{why}"),
        other => panic!("refused, not {other:?}"),
    }

    // An invalid build room size is refused on Enter/blur without sending anything.
    click(&mut vcx, "sandbox-room");
    for _ in 0..8 {
        vcx.simulate_keystrokes("backspace");
    }
    vcx.simulate_input("lots");
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    match wait_answer(&mut vcx, &part) {
        Some(Outcome::Failed(why)) => assert!(why.contains("not a size"), "{why}"),
        other => panic!("refused, not {other:?}"),
    }
    assert_eq!(sandbox(), Default::default(), "nothing was taken");

    // Pick valid folders, set env and room, each saving in real time.
    click(&mut vcx, "sandbox-room");
    for _ in 0..8 {
        vcx.simulate_keystrokes("backspace");
    }
    vcx.simulate_input("70G");
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert_eq!(wait_answer(&mut vcx, &part), None);

    click(&mut vcx, "sandbox-env");
    vcx.simulate_input("CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=8");
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert_eq!(wait_answer(&mut vcx, &part), None);

    for path in ["/usr/share", "/usr/lib"] {
        click(&mut vcx, "sandbox-show-add-folder");
        assert!(run.cx.did_prompt_for_paths());
        let p = PathBuf::from(path);
        run.cx.simulate_path_prompt_response(move |_| Some(vec![p]));
        pump(&mut vcx);
        assert_eq!(wait_answer(&mut vcx, &part), None);
    }

    let taken = sandbox();
    assert_eq!(taken.show, ["/usr/share", "/usr/lib"].map(PathBuf::from));
    assert_eq!(
        taken.env.get("CARGO_BUILD_JOBS").map(String::as_str),
        Some("8")
    );
    assert_eq!(taken.build_room, Some(ByteCount::gib(70)));
    pump_until(&mut vcx, "the part shows what was taken", |vcx| {
        vcx.read(|cx| part.read(cx).shown().clone()) == taken
    });
    assert_eq!(
        vcx.read(|cx| part.read(cx).paths().to_vec()),
        ["/usr/share", "/usr/lib"].map(PathBuf::from)
    );
    let fields: Vec<String> = vcx.read(|cx| {
        part.read(cx)
            .inputs()
            .iter()
            .map(|i| i.read(cx).text().to_owned())
            .collect()
    });
    assert_eq!(fields, ["CARGO_BUILD_JOBS=8 CARGO_INCREMENTAL=0", "70G"]);
}
