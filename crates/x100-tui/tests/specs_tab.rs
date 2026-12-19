mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-app/screenshots/review.toml");

fn a_project_whose_spec_folder_is_empty(run: &Run) -> ProjectId {
    let client = run.client.clone();
    run.long_waits();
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
        for change in [
            SettingChange::SpecDir("design".into()),
            SettingChange::MergeReview(Some(false)),
        ] {
            client
                .change_setting(project, change)
                .await
                .expect("the setting is taken");
        }
        project
    });
    run.settle(project);
    project
}

fn tab(screen: &mut Screen) -> Tab {
    screen.tui.app.project_ui().unwrap().tab
}

#[test]
fn the_specs_tab_is_hidden_until_a_spec_file_lands_and_no_key_reaches_it_before() {
    let script = SCRIPT.replace("write = \"README.md\"", "write = \"design/site.md\"");
    let run = Run::scripted(&script, &[]);
    let project = a_project_whose_spec_folder_is_empty(&run);
    let remember = tempfile::tempdir().unwrap();
    Remember::in_dir(Some(remember.path().into())).write(Some(project), "Specs");
    let mut screen = run.tui(Remember::in_dir(Some(remember.path().into())));
    let text = screen.wait_for(
        "an empty spec folder sends the remembered Specs tab to Agents",
        |s| {
            s.contains("4 Tasks")
                && !s.contains("Specs")
                && !s.contains("Reading the specs")
                && !s.contains("Spec files under")
        },
    );
    assert_eq!(tab(&mut screen), Tab::Agents, "{text}");
    screen.press(KeyCode::Char('3'));
    assert_eq!(
        tab(&mut screen),
        Tab::Agents,
        "3 opens nothing while Specs is hidden"
    );
    screen.press(KeyCode::Tab);
    assert_eq!(tab(&mut screen), Tab::Tasks, "Tab steps over it");
    screen.press(KeyCode::BackTab);
    assert_eq!(tab(&mut screen), Tab::Agents, "and so does BackTab");
    screen.tui.app.set_tab(Tab::Tasks);
    let link = x100_core::spec::SpecLink::parse("design/site.md#fernleaf").unwrap();
    screen.tui.app.open_spec_link(&link);
    let text = screen.wait_for("the link says why it did not open", |s| {
        s.contains(x100_client::spec_files::NO_SPECS)
    });
    assert_eq!(
        tab(&mut screen),
        Tab::Tasks,
        "a spec link while main has no spec file leaves the reader where they were: {text}"
    );
    assert!(
        text.contains(x100_client::spec_files::NO_SPECS),
        "and says why: {text}"
    );

    let client = run.client.clone();
    let question = client
        .project(project)
        .unwrap()
        .open_questions()
        .next()
        .expect("the lead waits for go")
        .message
        .id;
    run.rt
        .block_on(client.send_chat(project, "Go ahead", vec![], Some(question)))
        .expect("the answer is sent");
    screen.wait_for("the worker's spec file lands and shows the tab", |s| {
        s.contains("3 Specs")
    });
    assert!(
        client
            .project(project)
            .unwrap()
            .project()
            .unwrap()
            .after_merge
            .merged
            .is_some(),
        "the file came by a merge"
    );
    screen.press(KeyCode::Char('3'));
    assert_eq!(tab(&mut screen), Tab::Specs);
    screen.wait_for("the landed file is listed", |s| {
        s.contains("design/site.md")
    });
    screen.tui.app.set_tab(Tab::Tasks);
    screen.tui.app.open_spec_link(&link);
    assert_eq!(tab(&mut screen), Tab::Specs, "now the link opens the file");

    run.rt
        .block_on(client.change_setting(project, SettingChange::SpecDir("empty".into())))
        .expect("the setting is taken");
    screen.wait_for("an empty folder hides the tab", |s| !s.contains("Specs"));
    assert_eq!(
        tab(&mut screen),
        Tab::Agents,
        "the open Specs tab falls back"
    );
}
