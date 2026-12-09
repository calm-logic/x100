mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::team::TeamView;
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::Route;

const BRIEF: &str = "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

fn settled() -> Open {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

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

    fn team(&self) -> Entity<TeamView> {
        let main = self.main();
        self.vcx.read(|cx| main.read(cx).team().clone())
    }

    fn open_agent(&mut self, agent: AgentId) {
        let team = self.team();
        team.update(&mut self.vcx, |team, cx| team.open(Some(agent), cx));
        pump_until(&mut self.vcx, "the agent's thread is drawn", |vcx| {
            bounds(vcx, "thread-list-agent").is_some() && bounds(vcx, "thread-input").is_some()
        });
    }
}

fn indent(o: &mut Open, selector: String, base: gpui::Pixels) -> f32 {
    let b = bounds(&mut o.vcx, leak(selector.clone())).unwrap_or_else(|| panic!("{selector}"));
    f32::from(b.left() - base)
}

#[test]
fn the_team_tab_is_the_run_lineage_indented_by_depth_and_named_by_task_title() {
    let mut o = settled();
    let p = o.state();
    let (rows, more) = x100_client::team_view::hierarchy(&p, false);
    assert!(more, "the script leaves more than one idle run");
    assert!(rows.len() >= 3, "{} rows", rows.len());
    assert_eq!(rows[0].depth, 0);
    assert!(p.is_lead(rows[0].agent));
    assert_eq!(rows[0].title, "Fernleaf");

    for none in ["crumb-0", "drill-name", "thread-list-agent", "thread-input"] {
        assert!(bounds(&mut o.vcx, none).is_none(), "{none} above the table");
    }
    let lineage_holds = |rows: &[x100_client::team_view::TeamRow]| {
        let run = |id| p.run(id).unwrap();
        for (i, row) in rows.iter().enumerate().skip(1) {
            let parent = rows[..i]
                .iter()
                .rev()
                .find(|r| r.depth + 1 == row.depth)
                .unwrap_or_else(|| panic!("{} has no row above it", row.title));
            assert_eq!(run(row.run).run.parent, Some(parent.run), "{}", row.title);
            let task = run(row.run).run.task.and_then(|t| p.task(t)).unwrap();
            assert_eq!(row.title, task.task.title);
        }
    };
    lineage_holds(&rows);
    let selector = |row: &x100_client::team_view::TeamRow| format!("run-{}", row.run);
    let base = bounds(&mut o.vcx, leak(selector(&rows[0])))
        .expect("the project lead's row")
        .left();
    for row in &rows {
        let at = indent(&mut o, selector(row), base);
        assert!(
            (at - row.depth as f32 * 18.).abs() < 0.5,
            "{} is {at}px in at depth {}",
            row.title,
            row.depth
        );
    }

    click(&mut o.vcx, "idle-agents");
    let (all, _) = x100_client::team_view::hierarchy(&p, true);
    assert!(all.len() > rows.len());
    assert!(all.iter().any(|r| r.depth >= 2), "three levels of lineage");
    lineage_holds(&all);
    for row in &all {
        let at = indent(&mut o, selector(row), base);
        assert!((at - row.depth as f32 * 18.).abs() < 0.5, "{}", row.title);
    }

    let worker = all.iter().rev().find(|r| r.depth >= 2).expect("a worker");
    click(&mut o.vcx, leak(selector(worker)));
    let team = o.team();
    assert_eq!(o.vcx.read(|cx| team.read(cx).focus()), Some(worker.agent));
}

fn product(o: &Open) -> (AgentId, x100_core::id::TaskId) {
    let p = o.state();
    let id = p
        .agents()
        .find(|a| a.name == "Product")
        .expect("Product")
        .id;
    let task = p.current_task(id).expect("Product holds the PRD").task.id;
    (id, task)
}

fn type_and_send(o: &mut Open, text: &str) {
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input(text);
    o.vcx.simulate_keystrokes("enter");
    pump(&mut o.vcx);
}

#[test]
fn a_workers_page_is_its_header_over_its_thread_with_its_task_linked_and_sends_two_ways() {
    let mut o = settled();
    let (agent, task) = product(&o);
    o.open_agent(agent);
    let team = o.team();

    let head = bounds(&mut o.vcx, "drill-name").expect("the header row");
    let link = bounds(&mut o.vcx, "current-task").expect("the link to the task");
    let list = bounds(&mut o.vcx, "thread-list-agent").expect("the thread");
    let input = bounds(&mut o.vcx, "thread-input").expect("the composer");
    assert!(
        head.bottom() <= link.top() + gpui::px(4.),
        "{head:?} {link:?}"
    );
    assert!(
        link.bottom() <= list.top() + gpui::px(1.),
        "{link:?} {list:?}"
    );
    assert!(
        list.bottom() <= input.top() + gpui::px(1.),
        "{list:?} {input:?}"
    );
    assert!(list.size.height > gpui::px(250.), "{list:?}");
    assert!(bounds(&mut o.vcx, "team-table").is_none());
    let at = list.center();
    o.vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., 5.)),
        ..Default::default()
    });
    pump(&mut o.vcx);
    assert_eq!(bounds(&mut o.vcx, "current-task"), Some(link));
    let idle = o.state().agents().find(|a| a.name == "Backend").unwrap().id;
    assert!(o.state().current_task(idle).is_none());
    team.update(&mut o.vcx, |t, cx| t.open(Some(idle), cx));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "current-task").is_none());
    assert!(bounds(&mut o.vcx, "message-target").is_none());
    team.update(&mut o.vcx, |t, cx| t.open(Some(agent), cx));
    pump(&mut o.vcx);

    type_and_send(&mut o, "Check the new copy.");
    let want = "Check the new copy.";
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the daemon has the steering message", |_| {
        client.project(project).unwrap().messages().any(|m| {
            m.message.body == want && m.message.route == Route::BuilderToAgent { to: agent }
        })
    });
    let pane = o.vcx.read(|cx| team.read(cx).threads()).unwrap();
    pump_until(
        &mut o.vcx,
        "the thread shows the delivered message",
        |vcx| {
            vcx.read(|cx| {
                pane.read(cx)
                    .items_shown(cx)
                    .iter()
                    .any(|i| i.kind == "input" && i.text == "A message from the builder.")
            })
        },
    );
    let delivered = o
        .run
        .rt
        .block_on(x100_client::thread_view::read_agent_items(
            &client, project, agent,
        ))
        .unwrap();
    assert!(
        delivered.iter().any(|i| matches!(&i.body,
            x100_core::thread::ItemBody::Input { text, .. }
                if text.starts_with("A message from the builder.") && text.contains(want))),
        "the message reached the agent's run thread once delivered: {delivered:#?}"
    );
    assert_eq!(o.vcx.read(|cx| team.read(cx).draft(cx)), "");

    click(&mut o.vcx, "message-target");
    type_and_send(&mut o, "Is the audience named?");
    let main = o.main();
    main.update(&mut o.vcx, |m, cx| m.open_task(task, cx));
    let tasks = o
        .vcx
        .read(|cx| {
            main.read(cx)
                .tab_view::<x100_app::tasks::TasksView>(Tab::Tasks)
        })
        .expect("the Tasks tab");
    pump_until(&mut o.vcx, "the comment is on the task's thread", |vcx| {
        vcx.read(|cx| {
            tasks.read(cx).thread().is_some_and(|t| {
                t.read(cx).shown().is_some_and(|t| {
                    t.entries.iter().any(|e| {
                        matches!(&e.what, x100_client::roadmap::What::Comment { body, .. }
                            if body == "Is the audience named?")
                    })
                })
            })
        })
    });
    assert!(
        !client
            .project(project)
            .unwrap()
            .messages()
            .any(|m| m.message.body == "Is the audience named?")
    );
}

#[test]
fn chat_task_and_agent_threads_are_drawn_by_one_list_of_message_blocks() {
    let mut o = settled();
    let (agent, task) = product(&o);
    o.run
        .rt
        .block_on(o.client.comment(
            o.project,
            x100_core::comment::Target::Task(task),
            "Said here.",
            None,
        ))
        .expect("the comment");

    assert!(bounds(&mut o.vcx, "thread-list-chat").is_some(), "chat");
    assert!(bounds(&mut o.vcx, "thread-message").is_some());
    o.open_agent(agent);
    assert!(bounds(&mut o.vcx, "thread-list-agent").is_some(), "agent");

    let main = o.main();
    main.update(&mut o.vcx, |m, cx| m.open_task(task, cx));
    pump_until(&mut o.vcx, "the task's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-task").is_some() && bounds(vcx, "thread-message").is_some()
    });
}

#[test]
fn a_message_aimed_at_a_task_the_agent_left_is_steering_not_lost() {
    let mut o = settled();
    let (agent, task) = product(&o);
    let other = o
        .state()
        .tasks()
        .map(|t| t.task.id)
        .find(|t| *t != task)
        .expect("another task");
    o.open_agent(agent);
    let team = o.team();
    team.update(&mut o.vcx, |t, cx| t.aim_at_task(Some(other), cx));
    type_and_send(&mut o, "Is the audience named?");
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the message reached the agent", |_| {
        client.project(project).unwrap().messages().any(|m| {
            m.message.body == "Is the audience named?"
                && m.message.route == Route::BuilderToAgent { to: agent }
        })
    });
    assert_eq!(o.vcx.read(|cx| team.read(cx).task_target()), None);
    assert_eq!(o.vcx.read(|cx| team.read(cx).draft(cx)), "");
}

#[test]
fn a_link_to_a_run_of_the_lead_opens_the_leads_thread_and_a_way_back_to_the_table() {
    let mut o = settled();
    let p = o.state();
    let project_lead = p.project().unwrap().lead;
    let task = p
        .current_task(project_lead)
        .expect("the project lead's task")
        .task
        .id;
    let main = o.main();
    main.update(&mut o.vcx, |m, cx| m.open_task(task, cx));
    let tasks = o
        .vcx
        .read(|cx| {
            main.read(cx)
                .tab_view::<x100_app::tasks::TasksView>(Tab::Tasks)
        })
        .expect("the Tasks tab");
    pump_until(&mut o.vcx, "the task's runs are listed", |vcx| {
        vcx.read(|cx| {
            tasks.read(cx).thread().is_some_and(|t| {
                t.read(cx)
                    .runs()
                    .iter()
                    .any(|(k, _)| k.agent == project_lead)
            })
        })
    });
    let key = o
        .vcx
        .read(|cx| tasks.read(cx).thread().unwrap().read(cx).runs())
        .into_iter()
        .map(|(k, _)| k)
        .find(|k| k.agent == project_lead)
        .unwrap();
    main.update(&mut o.vcx, |m, cx| m.open_run(key, cx));
    pump_until(&mut o.vcx, "the project lead's thread is shown", |vcx| {
        bounds(vcx, "thread-list-agent").is_some()
    });
    assert!(bounds(&mut o.vcx, "team-table").is_none());
    click(&mut o.vcx, "crumb-0");
    pump_until(&mut o.vcx, "the table is back", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
}
