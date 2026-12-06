//! Reflection's settings in the terminal interface, against a real daemon: each of the three
//! triggers is turned off and on again from Settings, and the schedule is set to each of its
//! choices, and the daemon holds each change and nothing else.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::id::ProjectId;
use x100_core::signal::{AutoTrigger, ReflectEvery, ReflectionSettings};
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::{Setting, Target};
use x100_tui::remember::Remember;

fn held(run: &Run, project: ProjectId) -> ReflectionSettings {
    run.client
        .project(project)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .reflection
}

/// Waits until the daemon holds `want`.
fn until_held(run: &Run, project: ProjectId, want: ReflectionSettings) {
    let reached = run.rt.block_on(run.client.wait_for(WAIT, |s| {
        let p = s.projects.get(&project)?.project()?;
        (p.settings.reflection == want).then_some(())
    }));
    assert!(
        reached.is_ok(),
        "the daemon holds {:?}, not {want:?}",
        held(run, project)
    );
}

#[test]
fn each_trigger_and_each_schedule_is_set_from_settings_and_held_by_the_daemon() {
    let run = Run::start();
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .expect("the project is created")
        .project;
    run.caught_up(project);
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);
    let mut want = ReflectionSettings::NEW_PROJECT;
    assert_eq!(held(&run, project), want, "a new project's");

    for when in [
        AutoTrigger::RoundEnd,
        AutoTrigger::Stalled,
        AutoTrigger::Accepted,
    ] {
        for on in [false, true] {
            assert!(screen.select(&Target::Setting(Setting::Reflect(when))));
            screen.press(KeyCode::Enter);
            want.set(when, on);
            until_held(&run, project, want);
        }
    }

    for every in [
        ReflectEvery::SixHours,
        ReflectEvery::Daily,
        ReflectEvery::Off,
    ] {
        assert!(screen.select(&Target::Setting(Setting::ReflectEvery)));
        screen.press(KeyCode::Enter);
        want.every = every;
        until_held(&run, project, want);
        let words = x100_client::words::reflect_every(every);
        screen.wait_for(words, |s| {
            s.lines()
                .any(|l| l.contains("On a schedule") && l.trim_end().ends_with(words))
        });
    }
}
