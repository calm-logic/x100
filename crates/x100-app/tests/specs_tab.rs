mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{self, Item, MainPanel, Tab};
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

    fn open_tab(&self) -> Option<Tab> {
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
                p.open_questions().next().map(|_| ())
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
        .open_questions()
        .next()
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
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::Tab(Tab::Tasks), cx)));
    pump(&mut o.vcx);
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
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::Tab(Tab::Tasks), cx)));
    let link = SpecLink::parse("design/site.md#fernleaf").unwrap();
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::from(&link), cx)));
    pump_until(&mut o.vcx, "the spec is drawn at the heading", |vcx| {
        bounds(vcx, "spec-file-at").is_some()
    });
    let item = o.vcx.read(|cx| main.read(cx).shown_item().cloned());
    assert_eq!(item, Some(Item::Spec("design/site.md".into())));
    click(&mut o.vcx, "tab-Specs");
    assert_eq!(o.open_tab(), Some(Tab::Specs));
    o.set(SettingChange::SpecDir("empty".into()));
    pump_until(&mut o.vcx, "an empty spec folder hides the tab", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert_eq!(o.open_tab(), Some(Tab::Agents), "the open Specs tab falls back");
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

#[test]
fn a_spec_committed_outside_x100_shows_the_specs_tab_at_the_next_thing_that_happens() {
    let mut o = a_project_whose_spec_folder_is_empty();
    assert!(bounds(&mut o.vcx, "tab-Specs").is_none());
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(
        &dir,
        &[("design/by-hand.md", "# By hand\n")],
        "A spec by hand",
    );
    o.run
        .rt
        .block_on(o.client.send_chat(
            o.project,
            "I wrote design/by-hand.md.",
            vec![],
            None,
        ))
        .expect("the message is sent");
    pump_until(&mut o.vcx, "the Specs tab appears", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
}
