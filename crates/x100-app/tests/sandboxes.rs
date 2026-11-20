//! The project's sandboxes in the desktop app's Settings (R12), against a real daemon on the fake
//! harness and without a display: `~/.cargo` whole is refused beside Set for the registry token it
//! holds, a size the app cannot read is refused before the daemon is asked, and the toolchain's
//! parts with their variables and a build room are taken and shown again.

mod common;

use common::*;
use gpui::{Entity, VisualTestContext};
use x100_app::notice::Outcome;
use x100_app::settings::{SandboxesPart, SettingsView};
use x100_app::tabs::{MainPanel, Tab};
use x100_core::action::AskMeAbout;
use x100_core::capacity::ByteCount;
use x100_core::harness::{HarnessKind, HarnessModel, ModelName};
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;
use x100_proto::CreateProject;

const CLIMB: &str = include_str!("../screenshots/climb.toml");

/// Types the three fields, presses Set, and waits for the answer.
fn set(
    vcx: &mut VisualTestContext,
    part: &Entity<SandboxesPart>,
    fields: [&str; 3],
) -> Option<Outcome> {
    vcx.update(|_, cx| {
        part.update(cx, |p, cx| {
            for (input, text) in p.inputs().into_iter().zip(fields) {
                input.update(cx, |f, cx| f.set_text(text, cx));
            }
            p.set(cx);
        })
    });
    pump_until(vcx, "Set has an answer", |vcx| {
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
            reflection: Default::default(),
            allowed: [HarnessModel {
                harness,
                model: ModelName("fake-one".into()),
            }]
            .into_iter()
            .collect(),
        };
        let project = client
            .request(CreateProject {
                dir: None,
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
                    .is_set_up()
                    .then_some(())
            })
            .await
            .expect("the chief sets the project up");
        project
    });
    run.settle(&client, project);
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

    let home = std::env::var("HOME").expect("a home");
    match set(&mut vcx, &part, [&format!("{home}/.cargo"), "", "none"]) {
        Some(Outcome::Failed(why)) => assert!(why.contains("credentials"), "{why}"),
        other => panic!("refused, not {other:?}"),
    }
    match set(&mut vcx, &part, ["", "", "lots"]) {
        Some(Outcome::Failed(why)) => assert!(why.contains("not a size"), "{why}"),
        other => panic!("refused, not {other:?}"),
    }
    assert_eq!(sandbox(), Default::default(), "nothing was taken");

    let shown = "/usr/share:/usr/lib";
    assert_eq!(
        set(
            &mut vcx,
            &part,
            [shown, "CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=8", "70G"]
        ),
        None,
        "the daemon took it"
    );
    let taken = sandbox();
    assert_eq!(
        taken.show,
        ["/usr/share", "/usr/lib"].map(std::path::PathBuf::from)
    );
    assert_eq!(
        taken.env.get("CARGO_BUILD_JOBS").map(String::as_str),
        Some("8")
    );
    assert_eq!(taken.build_room, Some(ByteCount::gib(70)));
    pump_until(&mut vcx, "the part shows what was taken", |vcx| {
        vcx.read(|cx| part.read(cx).shown().clone()) == taken
    });
    let fields: Vec<String> = vcx.read(|cx| {
        part.read(cx)
            .inputs()
            .iter()
            .map(|i| i.read(cx).text().to_owned())
            .collect()
    });
    assert_eq!(
        fields,
        [shown, "CARGO_BUILD_JOBS=8 CARGO_INCREMENTAL=0", "70G"]
    );
}
