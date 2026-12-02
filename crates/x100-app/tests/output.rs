//! An agent's view in the window, against a real daemon running the Fernleaf script on the fake
//! clock: its output arriving as the script runs, one continuous output across a change of
//! driver with the change marked, and the output of an agent that runs agents, one switch away
//! from them.

mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::team::{AgentOutput, SegmentShown, TeamView};
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_proto::SetClock;

const BRIEF: &str = "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";
const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

fn team(
    window: WindowHandle<Shell>,
    vcx: &VisualTestContext,
    project: ProjectId,
) -> Entity<TeamView> {
    vcx.read(|cx| {
        let main = window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone();
        main.read(cx).team().clone()
    })
}

fn state(client: &Client, project: ProjectId) -> ProjectState {
    client
        .project(project)
        .expect("the client holds the project")
}

fn role(p: &ProjectState, name: &str) -> AgentId {
    p.agents()
        .find(|a| a.role == name)
        .unwrap_or_else(|| panic!("no agent {name}"))
        .id
}

fn output(vcx: &VisualTestContext, team: &Entity<TeamView>) -> Entity<AgentOutput> {
    vcx.read(|cx| team.read(cx).output())
        .expect("the agent's output is shown")
}

fn shown(vcx: &VisualTestContext, output: &Entity<AgentOutput>) -> Vec<SegmentShown> {
    vcx.read(|cx| output.read(cx).shown(cx))
}

/// Clicks a row of the Team tab as soon as it is listed, to catch its agent at work.
fn open(vcx: &mut VisualTestContext, row: &'static str) {
    let until = std::time::Instant::now() + WAIT;
    while bounds(vcx, row).is_none() {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(std::time::Instant::now() < until, "{row} was never listed");
    }
    let at = bounds(vcx, row).unwrap().center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// The window, with the brief sent from another client and the main panel open.
fn started(run: &mut Run) -> (Client, ProjectId, WindowHandle<Shell>, VisualTestContext) {
    let client = run.client();
    let project = run.fernleaf_project(&client);
    let (window, mut vcx) = run.open(client.clone());
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    (client, project, window, vcx)
}

#[test]
fn an_agent_three_levels_down_shows_its_output_as_it_works() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    open(&mut vcx, "agent-Tech");
    open(&mut vcx, "agent-Backend");
    open(&mut vcx, "agent-Migrations");
    let team = team(window, &vcx, project);
    let output = output(&vcx, &team);

    // Each different log seen while the script runs, until Migrations' turn has ended.
    let mut seen: Vec<String> = Vec::new();
    pump_until(&mut vcx, "Migrations' turn is shown", |vcx| {
        let text = shown(vcx, &output)
            .first()
            .map(|s| s.text.clone())
            .unwrap_or_default();
        let done = text.contains("── turn ended ──");
        if seen.last() != Some(&text) {
            seen.push(text);
        }
        done
    });
    run.settle(&client, project);
    eprintln!(
        "Migrations' log took {} different states while it was open",
        seen.len()
    );

    let p = state(&client, project);
    let migrations = role(&p, "Migrations");
    assert_eq!(vcx.read(|cx| output.read(cx).agent()), migrations);
    let segments = shown(&vcx, &output);
    assert_eq!(segments.len(), 1, "{segments:#?}");
    let log = &segments[0].text;
    let order = [
        "New Driver: fake-fernleaf · fake-brief ",
        "for the task “Write the schema migrations”",
        "started from a start pack of",
        "▸ turn started",
        "▸ write migrations/0001.sql",
        "▸ report ",
        "usage: 700 in · 200 out",
        "── turn ended ──",
    ];
    let mut at = 0;
    for part in order {
        let found = log[at..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} is not where it belongs in\n{log}"));
        at += found + part.len();
    }
}

#[test]
fn research_carries_on_across_two_drivers_with_the_change_marked() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    open(&mut vcx, "agent-Product");
    open(&mut vcx, "agent-Research");
    let team = team(window, &vcx, project);
    let output = output(&vcx, &team);
    pump_until(&mut vcx, "Research's first turn is shown", |vcx| {
        shown(vcx, &output)
            .first()
            .is_some_and(|s| s.text.contains("── turn ended ──"))
    });

    // An hour on, the job wakes Research on a new driver. Its output carries on in the same log,
    // live, with the change marked.
    let before = shown(&vcx, &output)[0].text.clone();
    run.rt
        .block_on(client.request(SetClock { at: START + HOUR }))
        .expect("the clock moves");
    run.settle(&client, project);
    pump_until(&mut vcx, "the second driver's report is shown", |vcx| {
        shown(vcx, &output)
            .last()
            .is_some_and(|s| s.text.contains("Two of three price per seat."))
    });
    // The first session reads on into the second, each in its own item of the stream.
    let segments = shown(&vcx, &output);
    assert_eq!(segments.len(), 2, "{segments:#?}");
    assert_eq!(segments[0].text.trim_end(), before.trim_end());
    let log = &segments[1].text;
    let marker = log
        .lines()
        .find(|l| l.contains("New Driver:") && l.contains("woken by inbox"))
        .unwrap_or_else(|| panic!("no inline New Driver marker in\n{log}"));
    assert!(
        marker.contains("New Driver: fake-fernleaf · fake-brief low - woken by inbox"),
        "{marker}"
    );
    assert!(log.find(marker).unwrap() < log.find("Two of three price per seat.").unwrap());
}

#[test]
fn an_agent_that_runs_agents_shows_its_own_output_too() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    let team = team(window, &vcx, project);
    let p = state(&client, project);
    let ceo = p.project().unwrap().ceo;
    pump_until(&mut vcx, "the CEO's leads are listed", |vcx| {
        bounds(vcx, "agent-Tech").is_some()
    });
    // The CEO runs three leads, so its terminal starts collapsed to a bottom strip showing its
    // latest thought.
    assert!(!vcx.read(|cx| team.read(cx).terminal_open()));
    assert!(bounds(&mut vcx, "terminal-strip").is_some());
    assert!(bounds(&mut vcx, "drill-output").is_none());

    // Clicking the strip expands the CEO's terminal under its leads without hiding them.
    click(&mut vcx, "terminal-strip");
    assert!(vcx.read(|cx| team.read(cx).terminal_open()));
    let output = output(&vcx, &team);
    assert_eq!(vcx.read(|cx| output.read(cx).agent()), ceo);
    pump_until(&mut vcx, "the CEO's turn is shown", |vcx| {
        shown(vcx, &output)
            .first()
            .is_some_and(|s| s.text.contains("── turn ended ──"))
    });
    assert!(
        bounds(&mut vcx, "agent-Tech").is_some(),
        "its leads stay visible in the top section"
    );

    // Its memories, skills and trials are folded; opening one keeps for this agent only.
    let open_sections = |vcx: &VisualTestContext, team: &Entity<TeamView>| {
        vcx.read(|cx| {
            let r = team.read(cx).reflection().expect("a reflection");
            r.read(cx).sections(cx).map(|s| s.open)
        })
    };
    assert_eq!(open_sections(&vcx, &team), [false; 5]);
    click(&mut vcx, "section-skills");
    assert_eq!(
        open_sections(&vcx, &team),
        [false, false, true, false, false]
    );
    click(&mut vcx, "terminal-strip");
    assert!(!vcx.read(|cx| team.read(cx).terminal_open()));
    assert!(bounds(&mut vcx, "agent-Tech").is_some());

    // The same for a lead that runs a worker, and going back to the CEO resets to collapsed.
    open(&mut vcx, "agent-Tech");
    assert!(!vcx.read(|cx| team.read(cx).terminal_open()));
    assert!(bounds(&mut vcx, "agent-Backend").is_some());
    click(&mut vcx, "terminal-strip");
    let tech = role(&state(&client, project), "Tech");
    assert_eq!(
        open_sections(&vcx, &team),
        [false; 5],
        "another agent opens with all folded"
    );
    let output = vcx
        .read(|cx| team.read(cx).output())
        .expect("Tech's output");
    assert_eq!(vcx.read(|cx| output.read(cx).agent()), tech);
    click(&mut vcx, "crumb-0");
    assert!(!vcx.read(|cx| team.read(cx).terminal_open()));
    assert!(bounds(&mut vcx, "agent-Tech").is_some());
}

/// Wheels the agent's output by `lines`, up for positive, with the pointer over its middle.
fn wheel(vcx: &mut VisualTestContext, lines: f32) {
    let at = bounds(vcx, "agent-output")
        .expect("the agent's output is drawn")
        .center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
        ..Default::default()
    });
    vcx.run_until_parked();
}

#[test]
fn older_driver_sessions_go_in_above_at_the_top_seam_and_the_latest_is_one_click_away() {
    // Each turn writes forty lines, so two sessions are more than the output holds.
    let long: String = (0..40)
        .map(|i| format!("Working on line {i}.\\n"))
        .collect();
    let script = format!(
        r#"
[harness]
name = "fake-stitch"

[[model]]
model = "fake-small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n" }}
repeat = true
steps = [
  {{ text = "{long}" }},
  {{ call = {{ message = {{ to = "builder", body = "ok", attachments = [] }} }} }},
]
"#
    );
    let mut run = Run::scripted(&script);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(x100_proto::CreateProject {
            dir: None,
            settings: None,
        }))
        .expect("project created")
        .project;
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ())))
        .expect("client holds project");

    // Four messages separated by 10m (> 5m cache TTL) create 4 distinct driver sessions on Chief.
    for n in 0..4u64 {
        if n > 0 {
            run.rt
                .block_on(client.request(SetClock {
                    at: START + std::time::Duration::from_secs(600 * n),
                }))
                .expect("clock advances");
            run.settle(&client, project);
        }
        run.rt
            .block_on(client.send_chat(project, &format!("ping {n}"), vec![], None))
            .expect("message sent");
        run.settle(&client, project);
    }

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    let team = team(window, &vcx, project);
    let output = output(&vcx, &team);
    pump_until(&mut vcx, "all 4 driver sessions arrive in output", |vcx| {
        vcx.read(|cx| output.read(cx).session_count()) >= 4
    });

    // The two most recent sessions are in the stream, one item each under its own marker, and
    // it follows the newest output.
    assert_eq!(vcx.read(|cx| output.read(cx).hidden_older_count()), 2);
    let initial = shown(&vcx, &output);
    assert_eq!(initial.len(), 2, "{initial:#?}");
    for s in &initial {
        assert_eq!(s.text.matches("New Driver:").count(), 1, "{}", s.text);
    }
    assert!(vcx.read(|cx| output.read(cx).following()));
    assert!(bounds(&mut vcx, "latest-output").is_none());

    // A little way up: it stops following, and the way back shows.
    wheel(&mut vcx, 3.);
    assert!(!vcx.read(|cx| output.read(cx).following()));
    assert_eq!(vcx.read(|cx| output.read(cx).hidden_older_count()), 2);
    assert!(bounds(&mut vcx, "latest-output").is_some());

    // Up to the seam at the top: the older sessions go in above it, and the session that was at
    // the top stays where it was.
    wheel(&mut vcx, 10_000.);
    let top = bounds(&mut vcx, "agent-output").unwrap().top();
    let was = bounds(&mut vcx, "segment-0").expect("the oldest session in the stream");
    assert_eq!(was.top(), top);
    wheel(&mut vcx, 1.);
    assert_eq!(vcx.read(|cx| output.read(cx).hidden_older_count()), 0);
    let all = shown(&vcx, &output);
    assert_eq!(all.len(), 4, "{all:#?}");
    assert_eq!(all[2].text, initial[0].text);
    let now = bounds(&mut vcx, "segment-2").expect("the same session, now third");
    assert_eq!(now.top(), was.top(), "what was on view did not move");
    // Further up, the sessions put in read on.
    wheel(&mut vcx, 10_000.);
    assert!(bounds(&mut vcx, "segment-0").is_some());

    // One click brings the newest output back, and it is followed again.
    click(&mut vcx, "latest-output");
    assert!(vcx.read(|cx| output.read(cx).following()));
    assert!(bounds(&mut vcx, "latest-output").is_none());
    let bottom = bounds(&mut vcx, "agent-output").unwrap().bottom();
    let newest = bounds(&mut vcx, "segment-3").expect("the newest session is on view");
    assert!(
        newest.bottom() <= bottom + gpui::px(1.),
        "{newest:?} {bottom:?}"
    );
    assert!(
        newest.bottom() > bottom - gpui::px(20.),
        "{newest:?} {bottom:?}"
    );
}
