mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::{AgentsView, ItemShown, ThreadPane};
use x100_app::shell::Shell;
use x100_app::zoom::{self, Zoom};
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
) -> Entity<AgentsView> {
    vcx.read(|cx| {
        let main = window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone();
        main.read(cx).agents().clone()
    })
}

fn turn_done(vcx: &mut VisualTestContext, pane: &Entity<ThreadPane>) -> bool {
    let title = vcx.read(|cx| pane.read(cx).title_text(cx));
    let worked = items(vcx, pane).iter().any(|i| i.kind == "work");
    worked && title.is_some_and(|t| t.ends_with(" · waiting") || t.ends_with(" · ended"))
}

fn state(client: &Client, project: ProjectId) -> ProjectState {
    client
        .project(project)
        .expect("the client holds the project")
}

fn role(p: &ProjectState, name: &str) -> AgentId {
    p.agents()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("no agent {name}"))
        .id
}

fn pane(vcx: &VisualTestContext, team: &Entity<AgentsView>) -> Entity<ThreadPane> {
    vcx.read(|cx| team.read(cx).pane(cx))
        .expect("the agent's thread is shown")
}

fn items(vcx: &mut VisualTestContext, pane: &Entity<ThreadPane>) -> Vec<ItemShown> {
    open_folds(vcx, pane);
    vcx.read(|cx| pane.read(cx).items_shown(cx))
}

fn row_of(client: &Client, project: ProjectId, name: &str) -> &'static str {
    let p = state(client, project);
    let run = p.latest_run(role(&p, name)).expect("a run").run.id;
    leak(format!("run-{run}"))
}

fn open(vcx: &mut VisualTestContext, client: &Client, project: ProjectId, name: &str) {
    let row = row_of(client, project, name);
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

fn started(run: &mut Run) -> (Client, ProjectId, WindowHandle<Shell>, VisualTestContext) {
    let client = run.client();
    let project = run.fernleaf_project(&client);
    let (window, mut vcx) = run.open(client.clone());
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Agents").is_some()
    });
    (client, project, window, vcx)
}

#[test]
fn an_agent_three_levels_down_shows_its_thread_as_it_works() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.rt
        .block_on(until(&client, project, "the Migrations agent joins", |p| {
            p.agents().any(|a| a.name == "Migrations").then_some(())
        }));
    open(&mut vcx, &client, project, "Migrations");
    let team = team(window, &vcx, project);
    let pane = pane(&vcx, &team);

    let mut seen: Vec<Vec<String>> = Vec::new();
    pump_until(&mut vcx, "Migrations' turn is shown", |vcx| {
        let now: Vec<String> = items(vcx, &pane).into_iter().map(|i| i.text).collect();
        let done = turn_done(vcx, &pane);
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
    let shown = items(&mut vcx, &pane);
    let kinds: Vec<&str> = shown.iter().map(|i| i.kind).collect();
    let order = ["input", "work"];
    let mut at = 0;
    for part in order {
        let found = kinds[at..]
            .iter()
            .position(|k| *k == part)
            .unwrap_or_else(|| panic!("{part:?} is not where it belongs in {kinds:?}"));
        at += found + 1;
    }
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
    let opened = items(&mut vcx, &pane);
    assert!(
        opened[work]
            .open
            .iter()
            .any(|l| l.contains("migrations/0001.sql")),
        "{opened:#?}"
    );
}

#[test]
fn a_run_row_that_moves_while_it_is_pressed_still_opens_its_agent() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    let row = row_of(&client, project, "Research");
    pump_until(&mut vcx, "Research is listed", |vcx| {
        bounds(vcx, row).is_some()
    });
    let at = bounds(&mut vcx, row).unwrap().center();
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: gpui::Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    vcx.update(|_, cx| zoom::set(cx, 2.0));
    vcx.run_until_parked();
    assert!(
        bounds(&mut vcx, row).is_none_or(|b| !b.contains(&at)),
        "the row moved from under the pointer while it was pressed"
    );
    vcx.simulate_event(gpui::MouseUpEvent {
        position: at,
        modifiers: gpui::Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: 1,
    });
    let research = role(&state(&client, project), "Research");
    let team = team(window, &vcx, project);
    assert_eq!(vcx.read(|cx| team.read(cx).focus(cx)), Some(research));
}

#[test]
fn research_carries_on_in_the_same_run_after_a_change_of_connection() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    open(&mut vcx, &client, project, "Research");
    let team = team(window, &vcx, project);
    let pane = pane(&vcx, &team);
    pump_until(&mut vcx, "Research's first turn is shown", |vcx| {
        turn_done(vcx, &pane)
    });
    let first = vcx
        .read(|cx| pane.read(cx).shown_key(cx))
        .expect("a run is shown");

    run.rt
        .block_on(client.request(SetClock { at: START + HOUR }))
        .expect("the clock moves");
    run.settle(&client, project);
    pump_until(&mut vcx, "the second connection has reported", |vcx| {
        let shown = items(vcx, &pane);
        let took_over = shown
            .iter()
            .position(|i| i.text.starts_with("A new connection took over"));
        let worked = shown.iter().rposition(|i| i.kind == "work");
        took_over.is_some() && worked > took_over && turn_done(vcx, &pane)
    });
    let work = items(&mut vcx, &pane)
        .iter()
        .rposition(|i| i.kind == "work")
        .unwrap();
    let key = vcx.read(|cx| pane.read(cx).item_keys())[work].clone();
    team.update(&mut vcx, |_, cx| {
        pane.update(cx, |t, cx| t.toggle(&key, cx));
    });
    assert!(
        items(&mut vcx, &pane)[work]
            .open
            .iter()
            .any(|l| l.contains("Two of three price per seat.")),
        "{:#?}",
        items(&mut vcx, &pane)
    );
    let second = vcx.read(|cx| pane.read(cx).shown_key(cx)).unwrap();
    assert_eq!(first, second, "the run's thread goes on across its leases");
    let shown = items(&mut vcx, &pane);
    assert!(
        shown
            .iter()
            .any(|i| i.kind == "separator" && i.text == "A new connection took over, on fake-brief"),
        "{shown:#?}"
    );
    let earlier = shown.iter().position(|i| i.kind == "work");
    let separator = shown
        .iter()
        .position(|i| i.kind == "separator" && i.text.starts_with("A new connection took over"));
    assert!(
        earlier.is_some() && earlier < separator,
        "the first lease's turn stays above the takeover: {shown:#?}"
    );
    let runs = vcx.read(|cx| pane.read(cx).run_keys(cx));
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].0, first);
}

#[test]
fn a_run_boundary_keeps_its_rules_and_its_whole_text_in_the_chat_column_at_150_percent() {
    let mut run = Run::start();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("zoom");
    std::fs::write(&file, "1.5\n").unwrap();
    run.cx.update(|cx| zoom::remember(cx, Zoom::at(file)));
    let (client, project, window, mut vcx) = started(&mut run);
    assert_eq!(zoom::level(), 1.5);
    run.settle(&client, project);
    run.rt
        .block_on(client.request(SetClock { at: START + HOUR }))
        .expect("the clock moves");
    run.settle(&client, project);
    let chat = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .thread()
            .expect("the lead's chat is drawn")
    });
    let took_over = |vcx: &mut VisualTestContext| {
        items(vcx, &chat)
            .iter()
            .position(|i| i.text.starts_with("A new connection took over"))
    };
    pump_until(&mut vcx, "the lead's takeover is listed", |vcx| {
        took_over(vcx).is_some()
    });
    let took_over = took_over(&mut vcx).unwrap();
    pump_until(&mut vcx, "the takeover is scrolled into view", |vcx| {
        let drawn = bounds(vcx, leak(format!("separator-text-chat-{took_over}"))).is_some();
        if !drawn {
            wheel(vcx, "thread-list-chat", 3.);
        }
        drawn
    });

    let list = bounds(&mut vcx, "thread-list-chat").expect("the chat's list");
    let shown = items(&mut vcx, &chat);
    let mut checked = Vec::new();
    for (at, item) in shown.iter().enumerate() {
        if !matches!(item.kind, "separator" | "pack" | "divider") {
            continue;
        }
        let Some(text) = bounds(&mut vcx, leak(format!("separator-text-chat-{at}"))) else {
            continue;
        };
        let row = bounds(&mut vcx, leak(format!("separator-chat-{at}"))).unwrap();
        let left = bounds(&mut vcx, leak(format!("separator-left-chat-{at}"))).unwrap();
        let right = bounds(&mut vcx, leak(format!("separator-right-chat-{at}"))).unwrap();
        let line = format!(
            "{:?} in a list {list:?}: row {row:?}, text {text:?}, rules {left:?} {right:?}",
            item.text
        );
        assert!(
            row.left() >= list.left() && row.right() <= list.right(),
            "{line}"
        );
        assert!(
            text.left() >= left.right() && text.right() <= right.left(),
            "{line}"
        );
        assert!(
            left.size.width >= gpui::px(16.) && right.size.width >= gpui::px(16.),
            "{line}"
        );
        assert!(text.size.height <= row.size.height, "{line}");
        checked.push(item.text.clone());
    }
    assert!(
        checked
            .iter()
            .any(|t| t.starts_with("A new connection took over")),
        "{checked:?} in {shown:#?}"
    );
}

#[test]
fn a_run_that_delegated_shows_its_own_thread_with_no_skills_or_events_buttons() {
    let mut run = Run::start();
    let (client, project, window, mut vcx) = started(&mut run);
    run.settle(&client, project);
    let team = team(window, &vcx, project);
    pump_until(&mut vcx, "the Agents tree is shown", |vcx| {
        bounds(vcx, "agents-tree").is_some()
    });
    let tech = role(&state(&client, project), "Tech");
    team.update(&mut vcx, |team, cx| team.open_agent(tech, cx));
    pump_until(&mut vcx, "a lead opens on its own thread", |vcx| {
        bounds(vcx, "thread-list").is_some()
    });
    assert!(bounds(&mut vcx, "thread-input").is_some());
    assert!(bounds(&mut vcx, "thread-strip").is_none());
    for gone in [
        "pane-Memory",
        "pane-Skills",
        "pane-Events",
        "agent-pane",
        "drill-name",
    ] {
        assert!(bounds(&mut vcx, gone).is_none(), "{gone} is drawn");
    }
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

    click(&mut vcx, "task-run-0");
    let team = team(window, &vcx, project);
    pump_until(
        &mut vcx,
        "the run's thread is shown on its agent's page",
        |vcx| {
            vcx.read(|cx| {
                team.read(cx)
                    .pane(cx)
                    .is_some_and(|p| p.read(cx).agent() == migrations)
            }) && bounds(vcx, "thread-header").is_some()
        },
    );
    let pane = pane(&vcx, &team);
    pump_until(&mut vcx, "its thread is shown", |vcx| {
        vcx.read(|cx| pane.read(cx).shown_key(cx)) == Some(key.clone())
            && items(vcx, &pane).iter().any(|i| i.kind == "input")
    });
}

fn wheel(vcx: &mut VisualTestContext, list: &'static str, lines: f32) {
    let at = bounds(vcx, list).expect("the thread is drawn").center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
        ..Default::default()
    });
    vcx.run_until_parked();
}

#[test]
fn a_long_thread_follows_its_newest_row_and_the_latest_is_one_click_away() {
    let says: String = (0..60)
        .map(|i| {
            format!(
                "  {{ text = \"Working on part {i}.\" }},\n  {{ call = {{ task = {{ search = {{ status = [\"open\"] }} }} }} }},\n"
            )
        })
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
when = {{ start_pack_contains = "NAME: Lead\n" }}
repeat = true
steps = [
{says}  {{ text = "ok" }},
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
        bounds(vcx, "tab-Agents").is_some()
    });
    let pane = vcx
        .read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(project)
                .unwrap()
                .chat
                .read(cx)
                .thread()
        })
        .unwrap();
    pump_until(&mut vcx, "the whole thread arrives", |vcx| {
        items(vcx, &pane)
            .iter()
            .filter(|i| i.kind == "message")
            .count()
            >= 60
    });

    assert!(bounds(&mut vcx, "latest-output").is_none());
    wheel(&mut vcx, "thread-list", 3.);
    assert!(bounds(&mut vcx, "latest-output").is_some());
    click(&mut vcx, "latest-output");
    assert!(bounds(&mut vcx, "latest-output").is_none());
    let list = bounds(&mut vcx, "thread-list").unwrap();
    assert!(list.size.height > gpui::px(100.), "{list:?}");
}
