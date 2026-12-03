//! An agent's thread in the window, against a real daemon running the Fernleaf script on the fake
//! clock: its thread arriving as the script runs, the runs of an agent across a change of driver,
//! and the thread of an agent that runs agents, one switch away from them.

mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::team::{ItemShown, TeamView, ThreadPane};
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

fn pane(vcx: &VisualTestContext, team: &Entity<TeamView>) -> Entity<ThreadPane> {
    vcx.read(|cx| team.read(cx).threads())
        .expect("the agent's thread is shown")
}

fn items(vcx: &VisualTestContext, pane: &Entity<ThreadPane>) -> Vec<ItemShown> {
    vcx.read(|cx| pane.read(cx).items_shown(cx))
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
fn an_agent_three_levels_down_shows_its_thread_as_it_works() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    open(&mut vcx, "agent-Tech");
    open(&mut vcx, "agent-Backend");
    open(&mut vcx, "agent-Migrations");
    let team = team(window, &vcx, project);
    let pane = pane(&vcx, &team);

    // Each different thread seen while the script runs, until Migrations' turn has ended.
    let mut seen: Vec<Vec<String>> = Vec::new();
    pump_until(&mut vcx, "Migrations' turn is shown", |vcx| {
        let now: Vec<String> = items(vcx, &pane).into_iter().map(|i| i.text).collect();
        let done = now.iter().any(|t| t == "Turn 1 ended");
        if seen.last() != Some(&now) {
            seen.push(now);
        }
        done
    });
    run.settle(&client, project);
    eprintln!(
        "Migrations' thread took {} different states while it was open",
        seen.len()
    );

    let p = state(&client, project);
    let migrations = role(&p, "Migrations");
    assert_eq!(vcx.read(|cx| pane.read(cx).agent()), migrations);
    let shown = items(&vcx, &pane);
    let kinds: Vec<&str> = shown.iter().map(|i| i.kind).collect();
    let order = [
        "separator",
        "separator",
        "input",
        "work",
        "action",
        "separator",
    ];
    let mut at = 0;
    for part in order {
        let found = kinds[at..]
            .iter()
            .position(|k| *k == part)
            .unwrap_or_else(|| panic!("{part:?} is not where it belongs in {kinds:?}"));
        at += found + 1;
    }
    // The task it was started for is what it was given, and the call it made is a row that opens.
    assert!(
        shown
            .iter()
            .any(|i| i.kind == "input" && i.text.contains("migrations")),
        "{shown:#?}"
    );
    let work = shown.iter().position(|i| i.kind == "work").unwrap();
    assert!(
        shown[work].text.starts_with("Used 2 tools") || shown[work].text.contains("tool"),
        "{shown:#?}"
    );
    assert!(
        shown[work].open.is_empty(),
        "work is folded until it is opened"
    );
    let key = vcx.read(|cx| pane.read(cx).item_keys())[work].clone();
    team.update(&mut vcx, |_, cx| {
        pane.update(cx, |t, cx| t.toggle(&key, cx));
    });
    let opened = items(&vcx, &pane);
    assert!(
        opened[work]
            .open
            .iter()
            .any(|l| l.contains("migrations/0001.sql")),
        "{opened:#?}"
    );
}

#[test]
fn research_carries_on_in_a_run_of_its_own_after_a_change_of_driver() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    open(&mut vcx, "agent-Product");
    open(&mut vcx, "agent-Research");
    let team = team(window, &vcx, project);
    let pane = pane(&vcx, &team);
    pump_until(&mut vcx, "Research's first turn is shown", |vcx| {
        items(vcx, &pane).iter().any(|i| i.text == "Turn 1 ended")
    });
    let first = vcx
        .read(|cx| pane.read(cx).shown_key(cx))
        .expect("a run is shown");

    // An hour on, the job wakes Research on a new driver. Its thread is a run of its own, shown
    // as the current one, with the change of driver marked in it, and the first stays one click
    // away among the earlier runs.
    run.rt
        .block_on(client.request(SetClock { at: START + HOUR }))
        .expect("the clock moves");
    run.settle(&client, project);
    pump_until(&mut vcx, "the second driver's turn is shown", |vcx| {
        items(vcx, &pane).iter().any(|i| i.text == "Turn 1 ended")
            && items(vcx, &pane).iter().any(|i| i.kind == "work")
    });
    // Its report is a call, a row that opens to what it said.
    let work = items(&vcx, &pane)
        .iter()
        .position(|i| i.kind == "work")
        .unwrap();
    let key = vcx.read(|cx| pane.read(cx).item_keys())[work].clone();
    team.update(&mut vcx, |_, cx| {
        pane.update(cx, |t, cx| t.toggle(&key, cx));
    });
    assert!(
        items(&vcx, &pane)[work]
            .open
            .iter()
            .any(|l| l.contains("Two of three price per seat.")),
        "{:#?}",
        items(&vcx, &pane)
    );
    let second = vcx.read(|cx| pane.read(cx).shown_key(cx)).unwrap();
    assert_ne!(first, second);
    assert_eq!(first.agent, second.agent);
    let shown = items(&vcx, &pane);
    assert!(
        shown
            .iter()
            .any(|i| i.kind == "separator" && i.text == "A new driver took over"),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|i| i.text.contains("migrations")),
        "the first run's thread is not repeated in the second: {shown:#?}"
    );
    pump_until(&mut vcx, "both runs are listed", |vcx| {
        vcx.read(|cx| pane.read(cx).run_keys(cx)).len() == 2
    });
    let runs = vcx.read(|cx| pane.read(cx).run_keys(cx));
    assert!(runs.iter().any(|(k, _)| *k == first));
    assert!(runs.iter().any(|(k, _)| *k == second));
}

#[test]
fn an_agent_that_runs_agents_shows_its_own_thread_too() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    let team = team(window, &vcx, project);
    let p = state(&client, project);
    let ceo = p.project().unwrap().ceo;
    pump_until(&mut vcx, "the CEO's leads are listed", |vcx| {
        bounds(vcx, "agent-Tech").is_some()
    });
    // The CEO runs three leads, so its thread starts collapsed to a bottom strip showing its
    // latest thought.
    assert!(!vcx.read(|cx| team.read(cx).thread_open()));
    assert!(bounds(&mut vcx, "thread-strip").is_some());
    assert!(bounds(&mut vcx, "drill-thread").is_none());

    // Clicking the strip expands the CEO's thread under its leads without hiding them.
    click(&mut vcx, "thread-strip");
    assert!(vcx.read(|cx| team.read(cx).thread_open()));
    let pane = pane(&vcx, &team);
    assert_eq!(vcx.read(|cx| pane.read(cx).agent()), ceo);
    pump_until(&mut vcx, "the CEO's turn is shown", |vcx| {
        items(vcx, &pane).iter().any(|i| i.text == "Turn 1 ended")
    });
    assert!(
        bounds(&mut vcx, "agent-Tech").is_some(),
        "its leads stay visible in the top section"
    );

    // The strip over an open thread names the thread, and does not say its last words twice.
    // Dragged tall, the thread leaves the team above it short: what is there starts at the top
    // of its pane and scrolls, and is not cut off at the top where it could not be reached.
    let divider = bounds(&mut vcx, "thread-resize-handle").expect("the resize handle");
    let (down, up) = (
        divider.center(),
        gpui::point(divider.center().x, divider.center().y - gpui::px(800.)),
    );
    vcx.simulate_mouse_down(down, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.simulate_mouse_move(up, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.simulate_mouse_up(up, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    let team_pane = bounds(&mut vcx, "agent-detail-pane").expect("the team above the thread");
    let first = bounds(&mut vcx, "agent-Tech").map(|b| b.top());
    assert!(
        team_pane.size.height < gpui::px(260.),
        "the team pane was not made short: {team_pane:?}"
    );
    let head = bounds(&mut vcx, "head").expect("the focused agent's head");
    assert!(
        head.top() >= team_pane.top() - gpui::px(1.),
        "the head is cut off above its pane: {head:?} in {team_pane:?} ({first:?})"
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
    click(&mut vcx, "thread-strip");
    assert!(!vcx.read(|cx| team.read(cx).thread_open()));
    assert!(bounds(&mut vcx, "agent-Tech").is_some());

    // The same for a lead that runs a worker, and going back to the CEO resets to collapsed.
    open(&mut vcx, "agent-Tech");
    assert!(!vcx.read(|cx| team.read(cx).thread_open()));
    assert!(bounds(&mut vcx, "agent-Backend").is_some());
    click(&mut vcx, "thread-strip");
    let tech = role(&state(&client, project), "Tech");
    assert_eq!(
        open_sections(&vcx, &team),
        [false; 5],
        "another agent opens with all folded"
    );
    let pane = vcx
        .read(|cx| team.read(cx).threads())
        .expect("Tech's thread");
    assert_eq!(vcx.read(|cx| pane.read(cx).agent()), tech);
    click(&mut vcx, "crumb-0");
    assert!(!vcx.read(|cx| team.read(cx).thread_open()));
    assert!(bounds(&mut vcx, "agent-Tech").is_some());
}

#[test]
fn a_tasks_discussion_lists_its_runs_and_one_opens_that_runs_thread_on_its_agent() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    let p = state(&client, project);
    let migrations = role(&p, "Migrations");
    let task = p
        .tasks()
        .find(|t| t.task.title == "Write the schema migrations")
        .expect("the task")
        .task
        .id;
    let main = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });

    // The task's discussion: the ask and what was said, and under its title the runs that acted
    // for it, each a link.
    main.update(&mut vcx, |m, cx| m.open_task(task, cx));
    let tasks = vcx
        .read(|cx| {
            main.read(cx)
                .tab_view::<x100_app::tasks::TasksView>(x100_app::tabs::Tab::Tasks)
        })
        .expect("the Tasks tab is open");
    pump_until(&mut vcx, "the task's runs are listed", |vcx| {
        vcx.read(|cx| {
            tasks
                .read(cx)
                .thread()
                .is_some_and(|t| !t.read(cx).runs().is_empty())
        })
    });
    let thread = vcx.read(|cx| tasks.read(cx).thread().cloned()).unwrap();
    let runs = vcx.read(|cx| thread.read(cx).runs());
    assert_eq!(runs.len(), 1, "{runs:?}");
    let (key, label) = runs[0].clone();
    assert_eq!(key.agent, migrations);
    assert!(label.starts_with("Run 1 · Migrations · "), "{label}");
    assert!(bounds(&mut vcx, "task-runs").is_some());

    // The link opens the Team tab on that agent, on that run's thread.
    click(&mut vcx, "task-run-0");
    let team = team(window, &vcx, project);
    pump_until(
        &mut vcx,
        "the run's thread is shown on its agent's page",
        |vcx| {
            vcx.read(|cx| {
                team.read(cx)
                    .threads()
                    .is_some_and(|p| p.read(cx).agent() == migrations)
            }) && bounds(vcx, "thread-bar").is_some()
        },
    );
    let pane = pane(&vcx, &team);
    pump_until(&mut vcx, "its thread is shown", |vcx| {
        vcx.read(|cx| pane.read(cx).shown_key(cx)) == Some(key.clone())
            && items(vcx, &pane).iter().any(|i| i.kind == "input")
    });
}

/// Wheels the agent's thread by `lines`, up for positive, with the pointer over its middle.
fn wheel(vcx: &mut VisualTestContext, lines: f32) {
    let at = bounds(vcx, "thread-list")
        .expect("the agent's thread is drawn")
        .center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
        ..Default::default()
    });
    vcx.run_until_parked();
}

#[test]
fn a_long_thread_follows_its_newest_row_and_the_latest_is_one_click_away() {
    // One turn says sixty things, so the thread is longer than the pane.
    let says: String = (0..60)
        .map(|i| format!("  {{ text = \"Working on part {i}.\" }},\n"))
        .collect();
    let script = format!(
        r#"
[harness]
name = "fake-long"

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
{says}  {{ call = {{ message = {{ to = "builder", body = "ok", attachments = [] }} }} }},
]
"#
    );
    let mut run = Run::scripted(&script);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .expect("project created")
        .project;
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ())))
        .expect("client holds project");
    run.rt
        .block_on(client.send_chat(project, "ping", vec![], None))
        .expect("message sent");
    run.settle(&client, project);

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    let team = team(window, &vcx, project);
    let pane = pane(&vcx, &team);
    pump_until(&mut vcx, "the whole thread arrives", |vcx| {
        items(vcx, &pane)
            .iter()
            .filter(|i| i.kind == "message")
            .count()
            >= 60
    });

    // It follows the newest, with no way back to show.
    assert!(bounds(&mut vcx, "latest-output").is_none());
    // A little way up: it stops following, and the way back shows.
    wheel(&mut vcx, 3.);
    assert!(bounds(&mut vcx, "latest-output").is_some());
    // One click brings the newest back, and it is followed again.
    click(&mut vcx, "latest-output");
    assert!(bounds(&mut vcx, "latest-output").is_none());
    let list = bounds(&mut vcx, "thread-list").unwrap();
    assert!(list.size.height > gpui::px(100.), "{list:?}");
}
