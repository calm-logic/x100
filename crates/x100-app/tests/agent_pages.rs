mod common;

use std::collections::BTreeSet;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::{AgentsView, INDENT, ThreadPane};
use x100_app::markdown::Ref;
use x100_app::shell::Shell;
use x100_app::side::{Entry, SidePanel};
use x100_app::tabs::{MainPanel, Tab};
use x100_client::Client;
use x100_client::team_view::{RunNode, tree};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::Route;
use x100_core::run::RunPurpose;
use x100_core::thread::ThreadKey;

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
        bounds(vcx, "agents-tree").is_some()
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

    fn side(&self) -> Entity<SidePanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .side
                .clone()
        })
    }

    fn chat_pane(&self) -> Entity<ThreadPane> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .chat
                .read(cx)
                .thread()
                .expect("the lead's chat")
        })
    }

    fn agents(&self) -> Entity<AgentsView> {
        let main = self.main();
        self.vcx.read(|cx| main.read(cx).agents().clone())
    }

    fn open_agent(&mut self, agent: AgentId) {
        let agents = self.agents();
        agents.update(&mut self.vcx, |a, cx| a.open_agent(agent, cx));
        pump_until(&mut self.vcx, "the agent's thread is drawn", |vcx| {
            bounds(vcx, "thread-list-agent").is_some() && bounds(vcx, "thread-input").is_some()
        });
    }

    fn stack(&self) -> Vec<Entry> {
        let side = self.side();
        self.vcx.read(|cx| side.read(cx).stack().to_vec())
    }
}

fn row(node: &RunNode) -> &'static str {
    leak(format!("run-{}", node.run))
}

fn label_left(o: &mut Open, node: &RunNode) -> gpui::Pixels {
    bounds(&mut o.vcx, leak(format!("node-{}", node.run)))
        .unwrap_or_else(|| panic!("{} is not drawn", node.label))
        .left()
}

#[test]
fn the_agents_tab_is_the_lineage_from_the_lead_named_by_task_and_a_collapsed_node_stays_collapsed()
{
    let mut o = settled();
    let p = o.state();
    let nodes = tree(&p, &BTreeSet::new());
    assert!(nodes.len() >= 3, "{} nodes", nodes.len());
    assert_eq!(nodes[0].depth, 0);
    assert!(p.is_lead(nodes[0].agent));
    assert_eq!(nodes[0].label, "Lead");
    assert!(
        nodes.iter().any(|n| n.depth >= 2),
        "three levels of lineage"
    );
    for (i, node) in nodes.iter().enumerate().skip(1) {
        let run = &p.run(node.run).unwrap().run;
        let parent = nodes[..i]
            .iter()
            .rev()
            .find(|n| n.depth + 1 == node.depth)
            .unwrap_or_else(|| panic!("{} has no node above it", node.label));
        assert_eq!(run.parent, Some(parent.run), "{}", node.label);
        let task = run.task.and_then(|t| p.task(t)).unwrap();
        match run.purpose {
            RunPurpose::Review => assert!(node.label.starts_with("Review of T-"), "{}", node.label),
            _ => assert_eq!(node.label, task.task.title),
        }
    }
    let base = label_left(&mut o, &nodes[0]);
    for node in &nodes {
        let at = f32::from(label_left(&mut o, node) - base);
        assert!(
            (at - node.depth as f32 * INDENT).abs() < 0.5,
            "{} is {at}px in at depth {}",
            node.label,
            node.depth
        );
    }
    for gone in [
        "pane-Skills",
        "pane-Events",
        "drill-name",
        "team-table",
        "idle-agents",
    ] {
        assert!(bounds(&mut o.vcx, gone).is_none(), "{gone} is drawn");
    }

    let shut = nodes
        .iter()
        .find(|n| n.depth == 1 && n.children > 0)
        .expect("a delegated run that delegated")
        .clone();
    let below: Vec<RunNode> = nodes
        .iter()
        .filter(|n| p.run(n.run).unwrap().run.parent == Some(shut.run))
        .cloned()
        .collect();
    assert!(below.iter().all(|n| bounds(&mut o.vcx, row(n)).is_some()));
    click(&mut o.vcx, leak(format!("toggle-{}", shut.run)));
    assert!(below.iter().all(|n| bounds(&mut o.vcx, row(n)).is_none()));
    assert!(bounds(&mut o.vcx, row(&shut)).is_some());
    click(&mut o.vcx, "tab-Tasks");
    assert!(bounds(&mut o.vcx, "agents-tree").is_none());
    click(&mut o.vcx, "tab-Agents");
    pump_until(&mut o.vcx, "the tree is back", |vcx| {
        bounds(vcx, "agents-tree").is_some()
    });
    assert!(below.iter().all(|n| bounds(&mut o.vcx, row(n)).is_none()));
    let agents = o.agents();
    assert!(o.vcx.read(|cx| agents.read(cx).is_collapsed(shut.run)));
    click(&mut o.vcx, leak(format!("toggle-{}", shut.run)));
    assert!(below.iter().all(|n| bounds(&mut o.vcx, row(n)).is_some()));

    let worker = nodes.iter().rev().find(|n| n.depth >= 2).expect("a worker");
    click(&mut o.vcx, row(worker));
    pump_until(&mut o.vcx, "the worker's run thread is drawn", |vcx| {
        bounds(vcx, "thread-list-agent").is_some() && bounds(vcx, "thread-header").is_some()
    });
    assert_eq!(
        o.vcx.read(|cx| agents.read(cx).opened(cx)),
        Some(worker.key())
    );
    let header = bounds(&mut o.vcx, "thread-header").unwrap();
    assert!(header.size.height < gpui::px(40.), "one line: {header:?}");
    for part in ["thread-title", "thread-status", "thread-task-agent"] {
        let b = bounds(&mut o.vcx, part).unwrap_or_else(|| panic!("{part}"));
        assert!(header.contains(&b.center()), "{part} {b:?} in {header:?}");
    }
    let pane = o.vcx.read(|cx| agents.read(cx).pane()).unwrap();
    let line = o.vcx.read(|cx| pane.read(cx).title_text(cx)).unwrap();
    assert!(line.starts_with(&worker.label), "{line}");
    for gone in [
        "pane-Skills",
        "pane-Events",
        "drill-name",
        "agent-pane",
        "thread-bar",
    ] {
        assert!(bounds(&mut o.vcx, gone).is_none(), "{gone} is drawn");
    }
}

#[test]
fn a_run_whose_agent_has_build_output_names_it_at_the_end_of_its_tree_row() {
    let mut o = settled();
    let p = o.state();
    let worker = tree(&p, &BTreeSet::new())
        .into_iter()
        .find(|n| n.depth > 0)
        .expect("a worker's run");
    let output = x100_core::sandbox::BuildOutput {
        at: START,
        dirs: vec![x100_core::sandbox::BuildDir {
            path: "/builds/target".into(),
            bytes: x100_core::capacity::ByteCount::gib(45),
        }],
        partial: false,
    };
    o.vcx.update(|window, _| window.remove_window());
    o.run.seed_events(
        o.project,
        START + std::time::Duration::from_secs(3 * 3600),
        vec![(
            x100_core::party::Actor::Builder,
            x100_core::event::ProjectEvent::BuildOutputMeasured {
                agent: worker.agent,
                output,
            },
        )],
    );
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the tree is drawn", |vcx| {
        bounds(vcx, "agents-tree").is_some()
    });
    let p = o.state();
    let cap = o
        .client
        .with_state(|s| s.daemon.settings().build_output_cap);
    let nodes = tree(&p, &BTreeSet::new());
    for node in &nodes {
        let builds = x100_client::team_view::builds(&p, cap, node);
        assert_eq!(
            builds.is_some(),
            node.agent == worker.agent,
            "{}",
            node.label
        );
        let drawn = bounds(&mut o.vcx, leak(format!("node-builds-{}", node.run)));
        assert_eq!(drawn.is_some(), builds.is_some(), "{}", node.label);
        let Some(drawn) = drawn else { continue };
        let state = bounds(&mut o.vcx, leak(format!("node-state-{}", node.run))).unwrap();
        let line = bounds(&mut o.vcx, row(node)).unwrap();
        assert!(drawn.left() >= state.right(), "{}", node.label);
        assert!(drawn.right() <= line.right(), "{}", node.label);
        assert!(drawn.size.width > gpui::px(0.), "{}", node.label);
    }
    assert_eq!(
        x100_client::team_view::builds(&p, cap, &worker).as_deref(),
        Some(format!("builds 45.0 GB (over the {cap} cap)").as_str())
    );
}

fn delegated_rows(o: &mut Open) -> Vec<(usize, ThreadKey)> {
    let pane = o.chat_pane();
    pump_until(
        &mut o.vcx,
        "the lead's delegations are drawn in its opened folds",
        |vcx| {
            open_folds(vcx, &pane);
            vcx.read(|cx| pane.read(cx).delegated_runs().len() >= 2)
        },
    );
    o.vcx.read(|cx| pane.read(cx).delegated_runs())
}

#[test]
fn a_delegated_row_in_the_lead_chat_opens_its_run_beside_the_chat_with_back_close_and_promote() {
    let mut o = settled();
    let rows = delegated_rows(&mut o);
    assert!(rows.len() >= 2, "the lead delegated twice: {rows:?}");
    let (first, run) = rows[0].clone();
    let selector = leak(format!("delegated-chat-{first}"));
    pump_until_drawn_scrolling_up(&mut o.vcx, "thread-list-chat", selector);
    click(&mut o.vcx, selector);
    assert_eq!(o.stack(), [Entry::Run(run.clone())]);
    pump_until(&mut o.vcx, "the run is drawn beside the chat", |vcx| {
        bounds(vcx, "thread-list-side").is_some()
    });
    let chat = bounds(&mut o.vcx, "chat-panel").unwrap();
    let side = bounds(&mut o.vcx, "side-panel").unwrap();
    assert!(
        chat.right() <= side.left() + gpui::px(1.),
        "{chat:?} {side:?}"
    );
    assert!(
        bounds(&mut o.vcx, "main-panel").is_none(),
        "the side panel takes the main panel's place"
    );
    let thread = bounds(&mut o.vcx, "thread-list-side").unwrap();
    let least = gpui::px(x100_app::shell::MIN_MAIN_WIDTH * x100_app::zoom::level());
    assert!(
        thread.size.width >= least,
        "{thread:?} is narrower than {least:?}"
    );
    assert!(bounds(&mut o.vcx, "side-back").is_none());

    pump_until(&mut o.vcx, "its header names its task", |vcx| {
        bounds(vcx, "thread-task-side").is_some()
    });
    let before = o.side().read_with(&o.vcx, |s, _| s.pane()).unwrap();
    click(&mut o.vcx, "thread-task-side");
    let task = o.state().run(run.run).unwrap().run.task.unwrap();
    assert_eq!(o.stack(), [Entry::Run(run.clone()), Entry::Task(task)]);
    click(&mut o.vcx, "side-back");
    assert_eq!(o.stack(), [Entry::Run(run.clone())]);
    let after = o.side().read_with(&o.vcx, |s, _| s.pane()).unwrap();
    assert_eq!(
        before.entity_id(),
        after.entity_id(),
        "Back shows the same pane, scrolled where it was"
    );
    assert!(bounds(&mut o.vcx, "side-back").is_none());

    let (second, other) = rows[1].clone();
    let selector = leak(format!("delegated-chat-{second}"));
    pump_until_drawn_scrolling_up(&mut o.vcx, "thread-list-chat", selector);
    click(&mut o.vcx, selector);
    assert_eq!(
        o.stack(),
        [Entry::Run(other.clone())],
        "a second link replaces it"
    );

    click(&mut o.vcx, "side-promote");
    assert!(o.stack().is_empty());
    assert!(bounds(&mut o.vcx, "side-panel").is_none());
    assert!(
        bounds(&mut o.vcx, "main-panel").is_some(),
        "promote brings it back"
    );
    let main = o.main();
    assert_eq!(o.vcx.read(|cx| main.read(cx).open_tab()), Tab::Agents);
    let agents = o.agents();
    assert_eq!(o.vcx.read(|cx| agents.read(cx).opened(cx)), Some(other));

    let selector = leak(format!("delegated-chat-{first}"));
    pump_until_drawn_scrolling_up(&mut o.vcx, "thread-list-chat", selector);
    click(&mut o.vcx, selector);
    assert!(bounds(&mut o.vcx, "side-panel").is_some());
    click(&mut o.vcx, "side-close");
    assert!(o.stack().is_empty());
    assert!(bounds(&mut o.vcx, "side-panel").is_none());
    assert!(
        bounds(&mut o.vcx, "main-panel").is_some(),
        "close brings it back"
    );
}

#[test]
fn a_run_or_agent_reference_in_a_thread_opens_that_runs_thread() {
    let mut o = settled();
    let p = o.state();
    let (product, _) = product(&o);
    let row = p
        .run_rows()
        .into_iter()
        .find(|r| r.run.agent != product && !p.is_lead(r.run.agent))
        .unwrap();
    let run = ThreadKey::run(row.run.agent, row.run.id);
    let pane = o.chat_pane();
    pane.update(&mut o.vcx, |t, cx| t.follow_ref(Ref::Run(row.run.id), cx));
    pump(&mut o.vcx);
    assert_eq!(o.stack(), [Entry::Run(run.clone())]);
    let latest = p.latest_run(product).unwrap().run.id;
    let side = o.side().read_with(&o.vcx, |s, _| s.pane()).unwrap();
    side.update(&mut o.vcx, |t, cx| t.follow_ref(Ref::Agent(product), cx));
    pump(&mut o.vcx);
    assert_eq!(
        o.stack(),
        [
            Entry::Run(run.clone()),
            Entry::Run(ThreadKey::run(product, latest))
        ]
    );
    click(&mut o.vcx, "side-close");
    o.open_agent(product);
    let agents = o.agents();
    let opened = o.vcx.read(|cx| agents.read(cx).pane()).unwrap();
    opened.update(&mut o.vcx, |t, cx| t.follow_ref(Ref::Run(row.run.id), cx));
    pump(&mut o.vcx);
    assert_eq!(o.vcx.read(|cx| agents.read(cx).opened(cx)), Some(run));
}

#[test]
fn a_run_link_drawn_in_a_lead_message_opens_its_run_beside_the_chat() {
    let mut o = settled();
    let p = o.state();
    let row = p
        .run_rows()
        .into_iter()
        .find(|r| !p.is_lead(r.run.agent))
        .unwrap();
    let message = x100_core::id::MessageId::from_u128(0x11c);
    o.vcx.update(|window, _| window.remove_window());
    o.run.seed_events(
        o.project,
        START + std::time::Duration::from_secs(3 * 3600),
        vec![(
            x100_core::party::Actor::Agent(p.project().unwrap().lead),
            x100_core::event::ProjectEvent::MessageSent(x100_core::message::Message {
                id: message,
                route: Route::LeadToBuilder,
                body: row.run.id.to_string(),
                attachments: vec![],
                in_reply_to: None,
                question: None,
            }),
        )],
    );
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    let post = leak(format!("post-message:{message}"));
    pump_until(&mut o.vcx, "the message is drawn", |vcx| {
        bounds(vcx, post).is_some()
    });
    assert!(o.stack().is_empty());
    let at = bounds(&mut o.vcx, post).unwrap();
    o.vcx.simulate_click(
        gpui::point(at.left() + gpui::px(4.), at.top() + gpui::px(8.)),
        gpui::Modifiers::none(),
    );
    pump(&mut o.vcx);
    assert_eq!(
        o.stack(),
        [Entry::Run(ThreadKey::run(row.run.agent, row.run.id))]
    );
    pump_until(&mut o.vcx, "the run is drawn beside the chat", |vcx| {
        bounds(vcx, "thread-list-side").is_some()
    });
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
    let team = o.agents();

    let head = bounds(&mut o.vcx, "thread-header").expect("the header line");
    let link = bounds(&mut o.vcx, "thread-task-agent").expect("the link to the task");
    let list = bounds(&mut o.vcx, "thread-list-agent").expect("the thread");
    let input = bounds(&mut o.vcx, "thread-input").expect("the composer");
    assert!(head.contains(&link.center()), "{head:?} {link:?}");
    assert!(
        head.bottom() <= list.top() + gpui::px(1.),
        "{head:?} {list:?}"
    );
    assert!(
        list.bottom() <= input.top() + gpui::px(1.),
        "{list:?} {input:?}"
    );
    assert!(list.size.height > gpui::px(250.), "{list:?}");
    let at = list.center();
    o.vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., 5.)),
        ..Default::default()
    });
    pump(&mut o.vcx);
    assert_eq!(bounds(&mut o.vcx, "thread-task-agent"), Some(link));
    let idle = o.state().agents().find(|a| a.name == "Backend").unwrap().id;
    assert!(o.state().current_task(idle).is_none());
    team.update(&mut o.vcx, |t, cx| t.open_agent(idle, cx));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "message-target").is_none());
    icon_with_tip(&mut o.vcx, "thread-send", "Send to agent");
    team.update(&mut o.vcx, |t, cx| t.open_agent(agent, cx));
    pump(&mut o.vcx);

    type_and_send(&mut o, "Check the new copy.");
    let want = "Check the new copy.";
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the daemon has the steering message", |_| {
        client.project(project).unwrap().messages().any(|m| {
            m.message.body == want && m.message.route == Route::BuilderToAgent { to: agent }
        })
    });
    let pane = o.vcx.read(|cx| team.read(cx).pane()).unwrap();
    pump_until(
        &mut o.vcx,
        "the thread shows the delivered message",
        |vcx| {
            open_folds(vcx, &pane);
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
    icon_with_tip(&mut o.vcx, "thread-send", "Send to current task");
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
fn a_path_in_a_tasks_comment_becomes_a_link_when_its_file_lands() {
    let mut o = settled();
    let (_, task) = product(&o);
    let main = o.main();
    main.update(&mut o.vcx, |m, cx| m.open_task(task, cx));
    pump_until(&mut o.vcx, "the task's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-task").is_some()
    });
    let on = x100_core::comment::Target::Task(task);
    let path = "src/later.rs";
    let project = o.project;
    o.run
        .rt
        .block_on(o.client.request(x100_proto::PauseProject { project }))
        .unwrap();
    o.run
        .rt
        .block_on(o.client.comment(project, on, path, None))
        .unwrap();
    for _ in 0..20 {
        pump(&mut o.vcx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let click = |o: &mut Open| {
        let at = bounds(&mut o.vcx, "thread-message").expect("the comment is drawn");
        for down in (8..at.size.height.as_f32() as u32).step_by(8) {
            o.vcx.simulate_click(
                gpui::point(at.left() + gpui::px(16.), at.top() + gpui::px(down as f32)),
                gpui::Modifiers::none(),
            );
            pump(&mut o.vcx);
        }
        o.stack()
    };
    assert!(click(&mut o).is_empty(), "it is not there yet");

    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(&dir, &[(path, "fn later() {}\n")], "It lands");
    o.run
        .rt
        .block_on(o.client.send_chat(o.project, "It landed.", vec![], None))
        .unwrap();
    for _ in 0..200 {
        if !click(&mut o).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        matches!(o.stack().as_slice(), [Entry::File(_)]),
        "{:?}",
        o.stack()
    );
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
    let team = o.agents();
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
fn a_task_row_opens_its_runs_thread_in_the_agents_tab_beside_the_tree() {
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
    main.update(&mut o.vcx, |m, cx| m.open_run(key.clone(), cx));
    pump_until(&mut o.vcx, "the project lead's thread is shown", |vcx| {
        bounds(vcx, "thread-list-agent").is_some()
    });
    assert_eq!(o.vcx.read(|cx| main.read(cx).open_tab()), Tab::Agents);
    let agents = o.agents();
    assert_eq!(
        o.vcx.read(|cx| agents.read(cx).opened(cx)),
        Some(key.clone())
    );
    assert!(
        bounds(&mut o.vcx, "agents-tree").is_some(),
        "the tree stays beside it"
    );
    assert!(bounds(&mut o.vcx, leak(format!("run-{}", key.run))).is_some());

    let pane = o.vcx.read(|cx| agents.read(cx).pane()).unwrap();
    for lines in [-5., 5., -50.] {
        let at = bounds(&mut o.vcx, "thread-list-agent").unwrap().center();
        o.vcx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
            ..Default::default()
        });
        pump(&mut o.vcx);
        assert_eq!(
            o.vcx.read(|cx| pane.read(cx).shown_key(cx)),
            Some(key.clone()),
            "a scroll of {lines} lines keeps the opened run"
        );
    }
}
