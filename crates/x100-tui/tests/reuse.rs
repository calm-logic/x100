mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, RunId};
use x100_core::run::Run as AgentRun;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::{Setting, Target};
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-app/screenshots/reuse.toml");

fn fernleaf(run: &Run) -> ProjectId {
    run.long_waits();
    let client = &run.client;
    run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Fernleaf".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the project is folded");
        let dir = code_dir(client, project).await;
        commit_files(&dir, &[("specs/brief.md", FERNLEAF_SPEC)], "The brief");
        project
    })
}

fn runs_of(p: &ProjectState, name: &str) -> Vec<AgentRun> {
    let agent = p
        .agents()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("{name} is on the team"))
        .id;
    let mut runs: Vec<_> = p.runs().filter(|r| r.run.agent == agent).collect();
    runs.sort_by_key(|r| r.opened_at);
    runs.into_iter().map(|r| r.run.clone()).collect()
}

fn send(run: &Run, project: ProjectId, body: &str) {
    run.rt
        .block_on(run.client.send_chat(project, body, vec![], None))
        .expect("the message is sent");
    run.settle(project);
}

#[test]
fn the_agents_tab_marks_a_reused_run_with_the_run_it_continues() {
    let run = Run::scripted(SCRIPT, &[]);
    let project = fernleaf(&run);
    send(&run, project, "Please.\nWRITE THE DOCS");
    let first: RunId = runs_of(&run.caught_up(project), "Docs")[0].id;
    send(
        &run,
        project,
        &format!("Next.\nAND THE NEW ROUTE\nRun: {first}"),
    );
    let docs = runs_of(&run.caught_up(project), "Docs");
    assert_eq!(docs.len(), 2, "{docs:?}");
    assert_eq!(docs[1].continues, Some(first));

    let mut screen = run.tui_sized(Remember::none(), 160, 40);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Agents);
    let text = screen.wait_for("the reused run is marked", |s| {
        s.contains(&format!("continues {first}"))
    });
    let line = text
        .lines()
        .find(|l| l.contains("continues"))
        .expect("one line says continues");
    assert!(line.contains("Document the new route"), "{text}");
    assert!(line.contains("Docs"), "{text}");
    assert_eq!(text.matches("continues").count(), 1, "{text}");
    capture("agents-reuse", &text);
}

#[test]
fn the_delegation_bounds_are_shown_and_set_from_the_settings_tab() {
    let run = Run::scripted(SCRIPT, &[]);
    let project = fernleaf(&run);
    let mut screen = run.tui_sized(Remember::none(), 160, 40);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);
    let text = screen.wait_for("the bounds are listed", |s| {
        s.contains("Open children per run")
    });
    assert!(text.contains("  Delegation depth          4"), "{text}");
    assert!(text.contains("  Open children per run     32"), "{text}");

    let held = |run: &Run| {
        let s = run.caught_up(project).project().unwrap().settings.clone();
        (s.max_delegation_depth, s.max_open_children)
    };
    for (setting, value, want) in [
        (Setting::MaxDelegationDepth, "2", (2, 32)),
        (Setting::MaxOpenChildren, "3", (2, 3)),
    ] {
        assert!(screen.select(&Target::Setting(setting)));
        screen.press(KeyCode::Enter);
        screen.type_text(value);
        screen.press(KeyCode::Enter);
        let client = run.client.clone();
        screen.wait_for("the daemon holds the new bound", |_| {
            client.project(project).and_then(|p| {
                p.project().map(|p| {
                    (
                        p.settings.max_delegation_depth,
                        p.settings.max_open_children,
                    )
                })
            }) == Some(want)
        });
        assert_eq!(held(&run), want);
    }
    let text = screen.wait_for("the tab shows both", |s| {
        s.contains("  Delegation depth          2") && s.contains("  Open children per run     3")
    });
    capture("settings-bounds", &text);

    assert!(screen.select(&Target::Setting(Setting::MaxOpenChildren)));
    screen.press(KeyCode::Enter);
    screen.type_text("0");
    screen.press(KeyCode::Enter);
    screen.wait_for("zero is refused", |s| {
        s.contains("Enter a whole number, 1 or more")
    });
    assert_eq!(held(&run), (2, 3));
}
