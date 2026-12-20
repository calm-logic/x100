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
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_proto::CreateProject;

const SET_UP: &str = r#"
[harness]
name = "fake-set-up"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "Set up", ask = "Set up.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Set up.", coverage = [{ requirement = "Record the request", spec = "specs/request.md#request", met = true, how = "Read the request spec." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn wait_answer(vcx: &mut VisualTestContext, part: &Entity<SandboxesPart>) -> Option<Outcome> {
    pump_until(vcx, "sandbox change has an answer", |vcx| {
        vcx.read(|cx| part.read(cx).outcome().cloned()) != Some(Outcome::Working)
    });
    vcx.read(|cx| part.read(cx).outcome().cloned())
}

#[test]
fn the_toolchain_is_shown_to_the_projects_sandboxes_from_settings_and_cargo_whole_is_refused() {
    let mut run = Run::scripted(SET_UP);
    let client = run.client();
    let project = run.rt.block_on(async {
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-set-up".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the script's harness")
        });
        let settings = Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            specs: true,
            spec_dir: "specs".into(),
            max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
            max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
            code_mode: false,
            after_merge: None,
            pipeline: Vec::new(),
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
        seed_request(&client, project).await;
        client
            .send_chat(project, "Set up\nA project to set up.", vec![], None)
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
            .expect("the project lead sets the project up");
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
