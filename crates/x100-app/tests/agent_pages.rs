//! The pages of the Team tab against a real daemon on the Fernleaf script: the chief's page is a
//! headerless table of the organisation, a worker's page is its header over its own thread with a
//! link to its current task, and chat, task, spec and agent threads are drawn by one set of parts.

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

/// The window on a project whose script has run to its end.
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

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// How far in the label of `role` is drawn, from the chief's.
fn indent(o: &mut Open, selector: String, base: gpui::Pixels) -> f32 {
    let b = bounds(&mut o.vcx, leak(selector.clone())).unwrap_or_else(|| panic!("{selector}"));
    f32::from(b.left() - base)
}

#[test]
fn the_chiefs_page_is_a_headerless_table_by_hierarchy_with_one_grey_idle_row() {
    let mut o = settled();
    let p = o.state();
    let (rows, more) = x100_client::team_view::hierarchy(&p, false);
    assert!(more, "the script leaves more than one idle agent");
    assert!(rows.len() >= 2 && rows[0].depth == 0, "{} rows", rows.len());
    assert!(rows.iter().any(|r| r.depth >= 1));

    // Headerless: no head, name or breadcrumb of an agent above the rows.
    for none in ["crumb-0", "drill-name", "thread-list-agent", "thread-input"] {
        assert!(bounds(&mut o.vcx, none).is_none(), "{none} above the table");
    }
    let role = |id| p.agent(id).unwrap().role.clone();
    let selector = |row: &x100_client::team_view::TeamRow| {
        format!(
            "{}-label-{}",
            if row.idle { "idle" } else { "working" },
            role(row.agent)
        )
    };
    let base = bounds(&mut o.vcx, leak(selector(&rows[0])))
        .expect("the chief's row")
        .left();
    for row in &rows {
        let at = indent(&mut o, selector(row), base);
        assert!(
            (at - row.depth as f32 * 18.).abs() < 0.5,
            "{} is {at}px in at depth {}",
            role(row.agent),
            row.depth
        );
    }
    // One idle agent is listed, the most recently used, and it is the grey one.
    assert_eq!(rows.iter().filter(|r| r.idle).count(), 1);

    // The ellipsis lists the rest of the idle agents, each by its depth.
    click(&mut o.vcx, "idle-agents");
    let (all, _) = x100_client::team_view::hierarchy(&p, true);
    assert!(all.iter().filter(|r| r.idle).count() >= 2);
    for row in &all {
        let at = indent(&mut o, selector(row), base);
        assert!(
            (at - row.depth as f32 * 18.).abs() < 0.5,
            "{}",
            role(row.agent)
        );
    }

    // A row opens that agent's page.
    let worker = all.iter().rev().find(|r| r.depth >= 2).expect("a worker");
    click(&mut o.vcx, leak(format!("agent-{}", role(worker.agent))));
    let team = o.team();
    assert_eq!(o.vcx.read(|cx| team.read(cx).focus()), Some(worker.agent));
}

/// The agent that holds a task while the script is over: Product, with the PRD.
fn product(o: &Open) -> (AgentId, x100_core::id::TaskId) {
    let p = o.state();
    let id = p
        .agents()
        .find(|a| a.role == "Product")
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

    // The header row, the link to the current task, the thread over the whole height, then the
    // composer, in that order; no table of agents.
    let head = bounds(&mut o.vcx, "head").expect("the header row");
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
    // Scrolling the thread leaves the link where it is.
    let at = list.center();
    o.vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., 5.)),
        ..Default::default()
    });
    pump(&mut o.vcx);
    assert_eq!(bounds(&mut o.vcx, "current-task"), Some(link));
    // An agent without a task has no link.
    let idle = o.state().agents().find(|a| a.role == "Backend").unwrap().id;
    assert!(o.state().current_task(idle).is_none());
    team.update(&mut o.vcx, |t, cx| t.open(Some(idle), cx));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "current-task").is_none());
    assert!(bounds(&mut o.vcx, "message-target").is_none());
    team.update(&mut o.vcx, |t, cx| t.open(Some(agent), cx));
    pump(&mut o.vcx);

    // Sent to the agent: the daemon takes it as a message from the builder to that agent, the
    // thread shows it and the box empties.
    type_and_send(&mut o, "Check the new copy.");
    let want = "Check the new copy.";
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the daemon has the steering message", |_| {
        client.project(project).unwrap().messages().any(|m| {
            m.message.body == want && m.message.route == Route::BuilderToAgent { to: agent }
        })
    });
    let pane = o.vcx.read(|cx| team.read(cx).threads()).unwrap();
    pump_until(&mut o.vcx, "the thread shows the message", |vcx| {
        vcx.read(|cx| {
            pane.read(cx)
                .items_shown(cx)
                .iter()
                .any(|i| i.kind == "message" && i.text == want)
        })
    });
    assert_eq!(o.vcx.read(|cx| team.read(cx).draft(cx)), "");

    // Sent to the task: a comment on its thread, and no message to the agent.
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
fn chat_task_spec_and_agent_threads_are_drawn_by_one_list_of_message_blocks() {
    let mut o = settled();
    let (agent, task) = product(&o);
    // Each thread has something said in it.
    let prd = x100_core::spec::SpecKind::Prd;
    let spec = x100_app::specs::SpecModel::read(&o.state(), prd)
        .and_then(|m| m.items.into_iter().next())
        .expect("the PRD has an item")
        .target;
    for on in [x100_core::comment::Target::Task(task), spec.clone()] {
        o.run
            .rt
            .block_on(o.client.comment(o.project, on, "Said here.", None))
            .expect("the comment");
    }

    // The chief's chat, beside whatever else is open.
    assert!(bounds(&mut o.vcx, "thread-list-chat").is_some(), "chat");
    assert!(bounds(&mut o.vcx, "thread-message").is_some());
    o.open_agent(agent);
    assert!(bounds(&mut o.vcx, "thread-list-agent").is_some(), "agent");

    let main = o.main();
    main.update(&mut o.vcx, |m, cx| m.open_task(task, cx));
    pump_until(&mut o.vcx, "the task's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-task").is_some() && bounds(vcx, "thread-message").is_some()
    });
    main.update(&mut o.vcx, |m, cx| m.open_spec(prd, None, None, cx));
    let specs = o
        .vcx
        .read(|cx| {
            main.read(cx)
                .tab_view::<x100_app::specs::SpecsView>(Tab::Specs)
        })
        .expect("the Specs tab");
    specs.update(&mut o.vcx, |s, cx| s.show_thread(spec, cx));
    pump_until(&mut o.vcx, "the spec's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-spec").is_some() && bounds(vcx, "thread-input").is_some()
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
    // The box was pointed at a task, and the agent has since moved to another.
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
fn a_link_to_a_run_of_the_chief_opens_the_chiefs_thread_and_a_way_back_to_the_table() {
    let mut o = settled();
    let p = o.state();
    let chief = p.project().unwrap().ceo;
    let task = p.current_task(chief).expect("the chief's task").task.id;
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
            tasks
                .read(cx)
                .thread()
                .is_some_and(|t| t.read(cx).runs().iter().any(|(k, _)| k.agent == chief))
        })
    });
    let key = o
        .vcx
        .read(|cx| tasks.read(cx).thread().unwrap().read(cx).runs())
        .into_iter()
        .map(|(k, _)| k)
        .find(|k| k.agent == chief)
        .unwrap();
    main.update(&mut o.vcx, |m, cx| m.open_run(key, cx));
    pump_until(&mut o.vcx, "the chief's thread is shown", |vcx| {
        bounds(vcx, "thread-list-agent").is_some()
    });
    assert!(bounds(&mut o.vcx, "team-table").is_none());
    // The table is one click away.
    click(&mut o.vcx, "crumb-0");
    pump_until(&mut o.vcx, "the table is back", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
}
