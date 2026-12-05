//! R3 in the terminal interface, against a real daemon on the fake harness: the builder turns on
//! "The chief reshapes the team" in Settings, a climb stalls and the chief adds a Research lead by
//! itself, the Team tab's history shows that change with the stall's signal, and `x` reverts it.

mod common;

use std::time::Duration;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::fold::ChangedBy;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective};
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::{Setting, Target};
use x100_tui::remember::Remember;

const CLIMB: &str = include_str!("../../x100d/tests/scripts/reshape.toml");

fn dump(client: &x100_client::Client, project: x100_core::id::ProjectId) -> String {
    let p = client.project(project).unwrap();
    let actions: Vec<_> = p
        .actions()
        .map(|a| {
            let what: String = format!("{:?}", a.action.request)
                .chars()
                .take(140)
                .collect();
            (what, a.state, a.error.clone())
        })
        .collect();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name()))
        .collect();
    let rounds: Vec<_> = p.rounds().map(|r| format!("{:?}", r.state)).collect();
    format!("{actions:#?}\n{tasks:?}\n{rounds:?}")
}

#[test]
fn the_setting_is_turned_on_in_settings_and_the_chiefs_change_is_shown_and_reverted() {
    let run = Run::scripted(CLIMB, &[]);
    run.long_waits();
    let client = &run.client;
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            dir: None,
            settings: None,
        }))
        .expect("the project is created")
        .project;
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);
    screen.wait_for("the setting is off", |s| {
        s.lines()
            .any(|l| l.contains("The chief reshapes the team") && l.trim_end().ends_with("Off"))
    });
    assert!(screen.select(&Target::Setting(Setting::ReshapeTeam)));
    screen.press(KeyCode::Enter);
    screen.wait_for("the setting is on", |s| {
        s.lines()
            .any(|l| l.contains("The chief reshapes the team") && l.trim_end().ends_with("On"))
    });

    run.rt.block_on(async {
        client
            .send_chat(project, "SETUP", vec![], None)
            .await
            .unwrap();
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let reported = p
                    .tasks()
                    .all(|t| !matches!(t.state, x100_core::task::TaskState::InProgress(_)));
                (p.project()?.is_set_up() && reported && p.tasks().count() > 0).then_some(())
            })
            .await
            .expect("the chief sets the project up and reports its first task");
        client
            .set_objective(
                project,
                Some(Objective {
                    command: "echo 5".into(),
                    dir: "".into(),
                    direction: Direction::Higher,
                    eval_limit: Duration::from_secs(60),
                    round_budget: Money::from_dollars(5),
                    round_time: None,
                    network: false,
                }),
            )
            .await
            .unwrap();
    });
    let change = run
        .rt
        .block_on(client.wait_for(Duration::from_secs(180), |s| {
            let p = s.projects.get(&project)?;
            p.team_history()
                .iter()
                .find(|c| c.by == ChangedBy::Chief)
                .map(|c| (c.seq, c.change.signals[0]))
        }))
        .unwrap_or_else(|_| panic!("the chief adds a lead by itself: {}", dump(client, project)));
    let (seq, stall) = change;

    screen.tui.app.set_tab(Tab::Team);
    let shown = screen.wait_for("the history shows the chief's change", |s| {
        s.contains("HISTORY OF THE TEAM") && s.contains("added Research as a lead")
    });
    for what in [
        "The chief, by the project's setting",
        "The chief formed the team",
        "The first team is not reverted",
        "Why: The best score has been 5 for three rounds.",
        &format!("Signal #{} score stalled", stall.0),
    ] {
        assert!(shown.contains(what), "{what:?} is not on\n{shown}");
    }

    // Research is at work on round 4 for a while; once it is done, x reverts the change. The
    // revert is also allowed in the moment between the chief adding Research and handing it its
    // task, which a key pressed then can miss, as it did every time inside a sandbox.
    run.rt
        .block_on(client.wait_for(Duration::from_secs(180), |s| {
            let p = s.projects.get(&project)?;
            p.tasks()
                .any(|t| {
                    t.task.title == "Find out why"
                        && matches!(t.state, x100_core::task::TaskState::Done(..))
                })
                .then_some(())?;
            p.revert(seq).ok().map(drop)
        }))
        .expect("the change can be reverted once Research is idle");
    assert!(screen.select(&Target::TeamChange(seq)));
    // Offered only once Research has nothing at work, which the screen catches up to after the
    // client does.
    screen.wait_for("the revert is offered", |s| s.contains("x reverts it."));
    screen.press(KeyCode::Char('x'));
    screen.press(KeyCode::Char('y'));
    screen.press(KeyCode::Enter);
    let reverted = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.team_change(seq)?.reverted_by
        }))
        .expect("the revert is in the log");
    screen.wait_for("the revert shows", |s| {
        s.contains("You reverted a change") && s.contains(&format!("Reverted at #{}.", reverted.0))
    });
    let p = client.project(project).unwrap();
    let team = &p.project().unwrap().team;
    let research = p.agents().find(|a| a.role == "Research").unwrap().id;
    assert!(team.is_retired(research));
}
