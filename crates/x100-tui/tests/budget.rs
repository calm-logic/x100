mod common;

use common::*;
use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::ByteCount;
use x100_core::settings::DaemonSetting;
use x100_proto::{CreateProject, SetDaemonSetting};
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100d/tests/scripts/capacity.toml");

#[test]
fn the_budget_tab_shows_a_nearly_spent_window_and_the_queue_in_start_order() {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let client = run.client.clone();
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
            .send_chat(project, "Start: go", vec![], None)
            .await
            .expect("the message is sent");
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let queued = p
                    .agents()
                    .filter(|a| matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_))))
                    .count();
                (queued == 3).then_some(())
            })
            .await
            .expect("three workers are queued");
        for setting in [
            DaemonSetting::MemoryFloor(ByteCount::gib(1)),
            DaemonSetting::DiskFloor(ByteCount::gib(2)),
        ] {
            client
                .request(SetDaemonSetting { setting })
                .await
                .expect("the setting is taken");
        }
        project
    });
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Budget);
    let text = screen.wait_for("the queue and the machine's room are shown", |s| {
        s.contains("connections live") && s.matches("expected 11 Nov 10:00:00").count() == 3
    });
    let line = |needle: &str| {
        text.lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no line with {needle:?} in\n{text}"))
    };
    assert!(
        line("5-hour").contains("96% used, resets 11 Nov 10:00:00"),
        "{text}"
    );
    assert!(line("7-day").contains("41% used"), "{text}");
    assert!(text.contains("fake-subscription account"), "{text}");
    let queue: Vec<&str> = text
        .lines()
        .skip_while(|l| !l.contains("QUEUED"))
        .filter(|l| l.contains("expected 11 Nov 10:00:00"))
        .collect();
    assert_eq!(queue.len(), 3, "{text}");
    for (row, (agent, task)) in queue.iter().zip([
        ("Urgent", "w-urgent"),
        ("Normal", "w-normal"),
        ("Later", "w-later"),
    ]) {
        assert!(row.contains(agent) && row.contains(task), "{row}");
    }
    assert!(
        text.contains("has used 96% of its 5-hour window and this work starts only below 90%"),
        "{text}"
    );
    assert!(line("Memory").contains("floor 1.0 GB"), "{text}");
    assert!(line("Disk").contains("floor 2.0 GB"), "{text}");
}
