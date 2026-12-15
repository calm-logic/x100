mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_client::Client;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::spec::SpecLink;
use x100_proto::CreateProject;

const REVIEW_SCRIPT: &str = include_str!("../screenshots/review.toml");

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

impl Open {
    fn main(&self) -> Entity<MainPanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        })
    }

    fn open_tab(&self) -> Tab {
        let main = self.main();
        self.vcx.read(|cx| main.read(cx).open_tab())
    }

    fn set(&self, change: SettingChange) {
        self.run
            .rt
            .block_on(self.client.change_setting(self.project, change))
            .expect("the setting is taken");
    }
}

fn a_project_whose_spec_folder_is_empty() -> Open {
    let script = REVIEW_SCRIPT.replace("write = \"README.md\"", "write = \"design/site.md\"");
    let mut run = Run::scripted(&script);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let mut said = p.messages().filter(|m| m.message.written.is_some());
                said.next().map(|_| ())
            })
            .await
            .expect("the project lead asks to be told to go");
        client
            .change_setting(project, SettingChange::SpecDir("design".into()))
            .await
            .expect("the spec folder moves to one main does not have");
        client
            .change_setting(project, SettingChange::MergeReview(Some(false)))
            .await
            .expect("merges land without review");
        project
    });
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Agents").is_some()
    });
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

fn go_ahead(o: &Open) {
    let question = o
        .client
        .project(o.project)
        .unwrap()
        .messages()
        .find(|m| m.message.written.is_some())
        .expect("the lead asks to be told to go")
        .message
        .id;
    o.run
        .rt
        .block_on(
            o.client
                .send_chat(o.project, "Go ahead", vec![], Some(question)),
        )
        .expect("the answer is sent");
}

#[test]
fn the_specs_tab_is_hidden_until_a_spec_file_lands_on_main_and_falls_back_to_agents() {
    let mut o = a_project_whose_spec_folder_is_empty();
    assert!(
        bounds(&mut o.vcx, "tab-Tasks").is_some(),
        "the tab bar is drawn"
    );
    assert!(
        bounds(&mut o.vcx, "tab-Specs").is_none(),
        "no spec file on main, no Specs tab"
    );
    let main = o.main();
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.open(Tab::Tasks, cx)));
    pump(&mut o.vcx);
    let link = SpecLink::parse("design/site.md#fernleaf").unwrap();
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.open_spec(&link, cx)));
    pump(&mut o.vcx);
    assert_eq!(
        o.open_tab(),
        Tab::Tasks,
        "a spec link while main has no spec file leaves the reader where they were"
    );
    assert_eq!(
        o.vcx.read(|cx| main.read(cx).spec_notice().cloned()),
        Some(x100_app::notice::Outcome::Unavailable(
            x100_client::spec_files::NO_SPECS.into()
        )),
        "and says why"
    );
    assert!(
        bounds(&mut o.vcx, "spec-notice").is_some(),
        "the notice is drawn"
    );

    go_ahead(&o);
    pump_until(
        &mut o.vcx,
        "the worker's spec file lands and shows the tab",
        |vcx| bounds(vcx, "tab-Specs").is_some(),
    );
    let merged = o.client.project(o.project).unwrap();
    assert!(
        merged.project().unwrap().after_merge.merged.is_some(),
        "the file came by a merge"
    );

    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.open(Tab::Tasks, cx)));
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.open_spec(&link, cx)));
    pump(&mut o.vcx);
    assert_eq!(o.open_tab(), Tab::Specs, "now the link opens the file");
    assert!(bounds(&mut o.vcx, "spec-notice").is_none());
    o.set(SettingChange::SpecDir("empty".into()));
    pump_until(&mut o.vcx, "an empty spec folder hides the tab", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert_eq!(o.open_tab(), Tab::Agents, "the open Specs tab falls back");
    o.set(SettingChange::SpecDir("design".into()));
    pump_until(&mut o.vcx, "the folder with a file shows it again", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
    o.set(SettingChange::Specs(false));
    pump_until(
        &mut o.vcx,
        "specs off hides it whatever main holds",
        |vcx| bounds(vcx, "tab-Specs").is_none(),
    );
}
