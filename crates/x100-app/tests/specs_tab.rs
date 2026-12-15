mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::found::FileTarget;
use x100_app::notice::Outcome;
use x100_app::shell::Shell;
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, MainPanel, Tab};
use x100_client::Client;
use x100_client::spec_files::NO_SPECS;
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
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    assert!(
        bounds(&mut o.vcx, "tab-Tasks").is_some(),
        "the tab bar is drawn"
    );
    assert!(
        bounds(&mut o.vcx, "tab-Specs").is_none(),
        "no spec file on main, no Specs tab"
    );
    let main = o.main();
    let link = SpecLink::parse("design/site.md#fernleaf").unwrap();
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::Tab(Tab::Tasks), cx)));
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::from(&link), cx)));
    pump_until(&mut o.vcx, "the link says why it goes nowhere", |vcx| {
        bounds(vcx, "spec-notice").is_some()
    });
    assert_eq!(o.open_tab(), Some(Tab::Tasks), "the open tab stays open");
    assert_eq!(
        o.vcx.read(|cx| main.read(cx).spec_notice().cloned()),
        Some(Outcome::Unavailable(NO_SPECS.into()))
    );
    click(&mut o.vcx, "tab-Tasks");
    assert!(
        bounds(&mut o.vcx, "spec-notice").is_none(),
        "the next click takes the notice away"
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
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::Tab(Tab::Tasks), cx)));
    o.vcx
        .update(|_, cx| main.update(cx, |m, cx| m.follow(tabs::Open::from(&link), cx)));
    pump_until(&mut o.vcx, "the spec is drawn at the heading", |vcx| {
        bounds(vcx, "file-heading").is_some()
    });
    let item = o.vcx.read(|cx| main.read(cx).shown_item().cloned());
    let site = FileTarget::main(o.project, "design/site.md".into(), None);
    assert_eq!(item, Some(Item::File(site.clone())));
    click(&mut o.vcx, "tab-Specs");
    assert_eq!(o.open_tab(), Some(Tab::Specs));
    o.set(SettingChange::SpecDir("empty".into()));
    pump_until(&mut o.vcx, "an empty spec folder hides the tab", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert_eq!(
        o.open_tab(),
        Some(Tab::Agents),
        "the open Specs tab falls back"
    );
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
    let items = |o: &Open| -> Vec<Item> {
        let main = o.main();
        o.vcx.read(|cx| {
            main.read(cx)
                .strip()
                .items()
                .map(|(_, i)| i.clone())
                .collect()
        })
    };
    assert_eq!(items(&o), [Item::File(site.clone())]);
    o.vcx.update(|window, _| window.remove_window());
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens again", |vcx| {
        bounds(vcx, "tab-Agents").is_some()
    });
    assert_eq!(items(&o), [Item::File(site)], "its file is still there");
    assert!(bounds(&mut o.vcx, "tab-Specs").is_none());
}

#[test]
fn a_spec_link_followed_before_the_specs_are_listed_waits_for_them_and_is_forgotten_for_another() {
    let mut o = a_project_whose_spec_folder_is_empty();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(
        &dir,
        &[("design/by-hand.md", "# By hand\n")],
        "A spec by hand",
    );
    let main = o.main();
    let link = SpecLink::parse("design/by-hand.md#by-hand").unwrap();
    let item = |o: &Open| o.vcx.read(|cx| main.read(cx).shown_item().cloned());
    main.update(&mut o.vcx, |m, cx| m.follow(tabs::Open::from(&link), cx));
    assert_eq!(item(&o), None, "nothing opens before the answer");
    main.update(&mut o.vcx, |m, cx| m.follow(tabs::Open::Tab(Tab::Log), cx));
    pump_until(&mut o.vcx, "the specs are listed", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
    assert_eq!(o.open_tab(), Some(Tab::Log), "the later click stands");

    main.update(&mut o.vcx, |m, cx| m.follow(tabs::Open::from(&link), cx));
    assert_eq!(
        item(&o),
        Some(Item::File(FileTarget::main(
            o.project,
            "design/by-hand.md".into(),
            None
        )))
    );
}

#[test]
fn a_spec_link_opens_a_spec_committed_outside_x100_that_no_one_has_listed() {
    let mut o = a_project_whose_spec_folder_is_empty();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(
        &dir,
        &[("design/by-hand.md", "# By hand\n")],
        "A spec by hand",
    );
    let main = o.main();
    let link = SpecLink::parse("design/by-hand.md#by-hand").unwrap();
    main.update(&mut o.vcx, |m, cx| m.follow(tabs::Open::from(&link), cx));
    pump_until(&mut o.vcx, "the spec is drawn at its heading", |vcx| {
        bounds(vcx, "file-heading").is_some()
    });
    assert!(bounds(&mut o.vcx, "spec-notice").is_none());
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
        .block_on(
            o.client
                .send_chat(o.project, "I wrote design/by-hand.md.", vec![], None),
        )
        .expect("the message is sent");
    pump_until(&mut o.vcx, "the Specs tab appears", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
}
