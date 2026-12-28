mod common;

use std::collections::BTreeSet;

use common::open::{Open, settled};
use common::*;
use x100_app::agents::RunView;
use x100_app::git::GitPlace;
use x100_app::markdown::Ref;
use x100_app::tabs::{self, Item, Title};
use x100_app::thread::ThreadView;
use x100_client::team_view::tree;
use x100_core::id::AgentId;
use x100_core::message::Route;
use x100_core::run::RunPurpose;
use x100_core::thread::ThreadKey;

fn title(o: &Open, key: &ThreadKey) -> Title {
    let main = o.main();
    o.vcx.read(|cx| {
        let main = main.read(cx);
        let id = main.strip().find(&Item::Run(key.clone()));
        main.title(id.expect("the run's tab")).unwrap().clone()
    })
}

#[test]
fn each_run_opens_in_a_tab_named_by_its_task_with_its_state_and_a_header_of_one_line() {
    let mut o = settled();
    let p = o.state();
    let nodes = tree(&p, &BTreeSet::new());
    assert!(nodes.len() >= 3, "{} nodes", nodes.len());
    assert!(p.is_lead(nodes[0].agent));
    assert_eq!(nodes[0].label, "Lead");
    assert!(
        nodes.iter().any(|n| n.depth >= 2),
        "three levels of lineage"
    );
    for node in &nodes {
        o.follow(tabs::Open::Run(node.key()));
        let title = title(&o, &node.key());
        let run = &p.run(node.run).unwrap().run;
        match (run.task.and_then(|t| p.task(t)), run.purpose) {
            (None, _) => assert_eq!(title.text, "Lead"),
            (Some(_), RunPurpose::Review) => {
                assert!(title.text.starts_with("Review of T-"), "{title:?}")
            }
            (Some(task), _) => assert_eq!(title.text, task.task.title),
        }
        let state = x100_client::team_view::phase_word(node.phase);
        assert_eq!(title.tip, format!("{}, {state}", node.label));
        assert!(title.face.is_some(), "{title:?}");
    }
    let opened: Vec<Item> = nodes.iter().map(|n| Item::Run(n.key())).collect();
    assert_eq!(o.items(), opened, "one tab for each run");

    let worker = nodes.iter().rev().find(|n| n.depth >= 2).expect("a worker");
    o.follow(tabs::Open::Run(worker.key()));
    pump_until(&mut o.vcx, "the worker's run thread is drawn", |vcx| {
        bounds(vcx, "thread-list-run").is_some() && bounds(vcx, "thread-task-run").is_some()
    });
    assert_eq!(o.items().len(), nodes.len(), "its tab is shown again");
    let header = bounds(&mut o.vcx, "thread-header").unwrap();
    assert!(
        header.size.height < x100_app::zoom::px(40.),
        "one line: {header:?}"
    );
    for part in ["thread-title", "thread-face"] {
        let b = bounds(&mut o.vcx, part).unwrap_or_else(|| panic!("{part}"));
        assert!(header.contains(&b.center()), "{part} {b:?} in {header:?}");
    }
    let view = o.view::<RunView>();
    let line = o
        .vcx
        .read(|cx| view.read(cx).pane().read(cx).title_text(cx))
        .unwrap();
    assert!(line.starts_with(&worker.label), "{line}");
    for gone in [
        "agents-tree",
        "run-dismiss",
        "pane-Skills",
        "pane-Events",
        "agent-pane",
    ] {
        assert!(bounds(&mut o.vcx, gone).is_none(), "{gone} is drawn");
    }
}

#[test]
fn a_run_whose_agent_has_build_output_says_so_in_its_tabs_tooltip() {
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
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let p = o.state();
    let cap = o
        .client
        .with_state(|s| s.daemon.settings().build_output_cap);
    let builds = format!(", builds 45.0 GB (over the {cap} cap)");
    for node in tree(&p, &BTreeSet::new()) {
        o.follow(tabs::Open::Run(node.key()));
        let tip = title(&o, &node.key()).tip;
        assert_eq!(
            tip.ends_with(&builds),
            node.agent == worker.agent,
            "{}: {tip}",
            node.label
        );
    }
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
fn a_delegated_row_in_the_lead_chat_opens_its_run_in_a_tab_and_again_shows_that_tab() {
    let mut o = settled();
    let rows = delegated_rows(&mut o);
    assert!(rows.len() >= 2, "the lead delegated twice: {rows:?}");
    let press = |o: &mut Open, row: usize| {
        let selector = leak(format!("delegated-chat-{row}"));
        pump_until_drawn_scrolling_up(&mut o.vcx, "thread-list-chat", selector);
        click(&mut o.vcx, selector);
    };
    let (first, run) = rows[0].clone();
    press(&mut o, first);
    assert_eq!(o.item(), Some(Item::Run(run.clone())));
    pump_until(&mut o.vcx, "the run is drawn beside the chat", |vcx| {
        bounds(vcx, "thread-list-run").is_some()
    });
    let chat = bounds(&mut o.vcx, "chat-panel").unwrap();
    let main = bounds(&mut o.vcx, "main-panel").unwrap();
    assert!(
        chat.right() <= main.left() + gpui::px(1.),
        "{chat:?} {main:?}"
    );

    pump_until(&mut o.vcx, "its header names its task", |vcx| {
        bounds(vcx, "thread-task-run").is_some()
    });
    click(&mut o.vcx, "thread-task-run");
    let task = o.state().run(run.run).unwrap().run.task.unwrap();
    assert_eq!(o.item(), Some(Item::Task(task)));

    let (second, other) = rows[1].clone();
    press(&mut o, second);
    assert_eq!(o.item(), Some(Item::Run(other.clone())));
    press(&mut o, first);
    assert_eq!(o.item(), Some(Item::Run(run.clone())));
    assert_eq!(
        o.items(),
        [Item::Run(run), Item::Task(task), Item::Run(other)],
        "each item has one tab"
    );
}

#[test]
fn a_run_or_agent_reference_in_a_thread_opens_that_runs_tab() {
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
    pane.update(&mut o.vcx, |_, cx| {
        cx.emit(tabs::Open::Ref(Ref::Run(row.run.id)));
    });
    pump(&mut o.vcx);
    assert_eq!(o.item(), Some(Item::Run(run.clone())));
    let latest = ThreadKey::run(product, p.latest_run(product).unwrap().run.id);
    let shown = o.view::<RunView>();
    shown.update(&mut o.vcx, |_, cx| {
        cx.emit(tabs::Open::Ref(Ref::Agent(product)));
    });
    pump(&mut o.vcx);
    assert_eq!(o.items(), [Item::Run(run), Item::Run(latest.clone())]);
    assert_eq!(o.item(), Some(Item::Run(latest)));
}

#[test]
fn a_run_link_drawn_in_a_lead_message_opens_its_tab() {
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
            x100_core::event::ProjectEvent::MessageSent(x100_core::message::Message::new(
                message,
                Route::LeadToBuilder,
                row.run.id.to_string(),
            )),
        )],
    );
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    let post = leak(format!("post-message:{message}"));
    let client = o.client.clone();
    let project = o.project;
    let run = row.run.id;
    let mut last = None;
    pump_until(
        &mut o.vcx,
        "the message and its run link are drawn",
        |vcx| {
            let now = bounds(vcx, post);
            let still = now.is_some() && now == last;
            last = now;
            still
                && client
                    .project(project)
                    .is_some_and(|p| x100_client::team_view::run_label(&p, run).is_some())
        },
    );
    assert_eq!(o.items(), []);
    let at = bounds(&mut o.vcx, post).unwrap();
    o.vcx.simulate_click(
        gpui::point(at.left() + gpui::px(4.), at.top() + gpui::px(8.)),
        gpui::Modifiers::none(),
    );
    let want = Item::Run(ThreadKey::run(row.run.agent, row.run.id));
    let main = o.main();
    pump_until(&mut o.vcx, "the run's tab is open", |vcx| {
        vcx.read(|cx| main.read(cx).shown_item().cloned()) == Some(want.clone())
    });
    assert_eq!(o.item(), Some(want));
    pump_until(&mut o.vcx, "the run is drawn", |vcx| {
        bounds(vcx, "thread-list-run").is_some()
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

fn type_and_send(o: &mut Open, text: &str, tip: &str) {
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input(text);
    pump(&mut o.vcx);
    icon_with_tip(&mut o.vcx, "thread-send", tip);
    o.vcx.simulate_keystrokes("enter");
    pump(&mut o.vcx);
}

#[test]
fn a_workers_composer_messages_the_agent_and_its_sticky_link_opens_the_task_discussion() {
    let mut o = settled();
    let (agent, task) = product(&o);
    let page = o.open_agent(agent);

    let head = bounds(&mut o.vcx, "thread-header").expect("the header line");
    let link = bounds(&mut o.vcx, "thread-task-run").expect("the link to the task");
    let list = bounds(&mut o.vcx, "thread-list-run").expect("the thread");
    let input = bounds(&mut o.vcx, "thread-input").expect("the composer");
    assert!(
        link.top() >= head.bottom() - gpui::px(1.)
            && link.bottom() <= list.top() + gpui::px(1.)
            && link.size.height < x100_app::zoom::px(40.),
        "{head:?} {link:?}"
    );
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
    assert_eq!(bounds(&mut o.vcx, "thread-task-run"), Some(link));
    let state = o.state();
    let lead = state.project().unwrap().lead;
    assert_eq!(state.latest_run(lead).unwrap().run.task, None);
    o.follow(tabs::Open::Agent(lead));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "message-target").is_none());
    assert!(bounds(&mut o.vcx, "thread-send").is_none());
    icon_with_tip(
        &mut o.vcx,
        "focus-lead-composer",
        "Focus the Lead chat composer",
    );
    assert_eq!(o.open_agent(agent).entity_id(), page.entity_id());

    type_and_send(&mut o, "Check the new copy.", "Send to agent");
    let want = "Check the new copy.";
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the daemon has the steering message", |_| {
        client.project(project).unwrap().messages().any(|m| {
            m.message.body == want && m.message.route == Route::BuilderToAgent { to: agent }
        })
    });
    let pane = page.read_with(&o.vcx, |run, _| run.pane().clone());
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
    let messages = pane.read_with(&o.vcx, |pane, cx| pane.items_shown(cx));
    assert_eq!(
        messages
            .iter()
            .filter(|i| i.kind == "message" && i.text == want)
            .count(),
        1,
        "{messages:?}"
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
    assert_eq!(page.read_with(&o.vcx, |run, cx| run.draft(cx)), "");

    assert!(bounds(&mut o.vcx, "message-target").is_none());
    click(&mut o.vcx, "thread-task-run");
    assert_eq!(o.item(), Some(Item::Task(task)));
    type_and_send(&mut o, "Is the audience named?", "Comment");
    let thread = o.view::<ThreadView>();
    pump_until(&mut o.vcx, "the comment is on the task's thread", |vcx| {
        vcx.read(|cx| {
            thread.read(cx).shown().is_some_and(|t| {
                t.entries.iter().any(|e| {
                    matches!(&e.what, x100_client::roadmap::What::Comment { body, .. }
                        if body == "Is the audience named?")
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

    pump_until(&mut o.vcx, "the lead's chat is drawn", |vcx| {
        bounds(vcx, "thread-list-chat").is_some() && bounds(vcx, "thread-message").is_some()
    });
    o.open_agent(agent);
    assert!(bounds(&mut o.vcx, "thread-list-run").is_some(), "agent");

    o.follow(tabs::Open::Task(task));
    pump_until(&mut o.vcx, "the task's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-task").is_some() && bounds(vcx, "thread-message").is_some()
    });
}

#[test]
fn a_path_in_a_tasks_comment_becomes_a_link_when_its_file_lands() {
    let mut o = settled();
    let (_, task) = product(&o);
    o.follow(tabs::Open::Task(task));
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
        matches!(o.item(), Some(Item::File(_)))
    };
    assert!(!click(&mut o), "it is not there yet");

    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(&dir, &[(path, "fn later() {}\n")], "It lands");
    o.run
        .rt
        .block_on(o.client.send_chat(o.project, "It landed.", vec![], None))
        .unwrap();
    for _ in 0..200 {
        if click(&mut o) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(matches!(o.item(), Some(Item::File(_))), "{:?}", o.item());
}

#[test]
fn a_short_commit_id_in_a_comment_opens_that_commit_even_off_main() {
    let mut o = settled();
    let (_, task) = product(&o);
    let (project, on) = (o.project, x100_core::comment::Target::Task(task));
    o.run
        .rt
        .block_on(o.client.request(x100_proto::PauseProject { project }))
        .unwrap();
    let dir = o.run.rt.block_on(code_dir(&o.client, project));
    git(&dir, &["checkout", "-q", "-b", "side"]);
    commit_files(&dir, &[("side.txt", "side\n")], "Only on a branch");
    let side = x100_store::Git::new(&dir).resolve("side").unwrap();
    git(&dir, &["checkout", "-q", "main"]);
    o.run
        .rt
        .block_on(o.client.comment(project, on, &side.0[..7], None))
        .unwrap();
    o.follow(tabs::Open::Task(task));
    let opened = Some(Item::Git(GitPlace::Commit(side)));
    pump_until(&mut o.vcx, "the comment is drawn", |vcx| {
        bounds(vcx, "thread-message").is_some()
    });
    for _ in 0..200 {
        let Some(at) = bounds(&mut o.vcx, "thread-message") else {
            break;
        };
        for down in (8..at.size.height.as_f32() as u32).step_by(8) {
            let text = gpui::point(at.left() + gpui::px(16.), at.top() + gpui::px(down as f32));
            o.vcx.simulate_click(text, gpui::Modifiers::none());
            pump(&mut o.vcx);
        }
        if o.item() == opened {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(o.item(), opened);
    pump_until(&mut o.vcx, "the commit is drawn", |vcx| {
        bounds(vcx, "git-summary").is_some()
    });
}

#[test]
fn a_skill_and_an_event_open_their_details() {
    use x100_app::detail::{DetailView, Subject};
    use x100_core::skill::{SkillName, SkillScope};
    let mut o = settled();
    let name = SkillName("game-playtest".into());
    let written = o
        .run
        .rt
        .block_on(o.client.request(x100_proto::WriteSkill {
            project: Some(o.project),
            scope: SkillScope::Project,
            name: name.clone(),
            text: "---\nname: game-playtest\ndescription: Play it.\n---\n\nServe it.\n".into(),
            base_revision: None,
        }))
        .expect("the skill is written");
    let (session, project) = (
        o.window
            .read_with(&o.vcx, |s, _| s.session().clone())
            .unwrap(),
        o.project,
    );
    pump_until(&mut o.vcx, "the skills it may use are known", |vcx| {
        vcx.read(|cx| session.read(cx).shelf_holds(project, "design"))
    });
    o.follow(tabs::Open::Skill(name.clone()));
    let read = |o: &mut Open| {
        let view = o.view::<DetailView>();
        pump_until(&mut o.vcx, "the detail is read", |vcx| {
            vcx.read(|cx| view.read(cx).is_read()) && bounds(vcx, "detail-title").is_some()
        });
        view
    };
    let view = read(&mut o);
    let subject = o.vcx.read(|cx| view.read(cx).subject().clone());
    assert_eq!(subject, Subject::Skill(name));

    click(&mut o.vcx, "detail-link-1");
    let commit = GitPlace::Commit(written.commit);
    assert_eq!(o.item(), Some(Item::Git(commit)));
    pump_until(&mut o.vcx, "the skill's commit is drawn", |vcx| {
        bounds(vcx, "git-summary").is_some()
    });

    let (_, task) = product(&o);
    let events = o
        .run
        .rt
        .block_on(o.client.read_events_before(o.project, None, 500))
        .unwrap();
    let opened = events
        .iter()
        .find(|e| {
            matches!(&e.event, x100_core::event::ProjectEvent::TaskOpened { task: t, .. } if t.id == task)
        })
        .expect("the task was opened");
    o.follow(tabs::Open::Event(opened.seq));
    read(&mut o);
    click(&mut o.vcx, "detail-link-1");
    assert_eq!(o.item(), Some(Item::Task(task)));
}

#[test]
fn the_icon_in_a_header_opens_and_closes_its_details() {
    let mut o = settled();
    let (_, task) = product(&o);
    let agent = o.state().project().unwrap().lead;
    for (open, icon) in [
        (tabs::Open::Task(task), "task-face"),
        (tabs::Open::Agent(agent), "thread-face"),
    ] {
        o.follow(open);
        let details = leak(format!("{icon}-details"));
        pump_until(&mut o.vcx, "the icon is drawn", |vcx| {
            bounds(vcx, icon).is_some()
        });
        assert!(bounds(&mut o.vcx, details).is_none(), "{icon}");
        click(&mut o.vcx, icon);
        pump_until(&mut o.vcx, "the details open", |vcx| {
            bounds(vcx, details).is_some()
        });
        click(&mut o.vcx, icon);
        pump(&mut o.vcx);
        assert!(bounds(&mut o.vcx, details).is_none(), "{icon} closes again");
    }
}

#[test]
fn a_task_leads_to_the_one_above_it_and_folds_the_ones_below() {
    let mut o = settled();
    let p = o.state();
    let (parent, child) = p
        .tasks()
        .find_map(|t| Some((t.task.parent?, t.task.id)))
        .expect("a task under another");
    let mut top = parent;
    while let Some(above) = p.task(top).unwrap().task.parent {
        top = above;
    }
    o.follow(tabs::Open::Task(parent));
    let under = o.view::<ThreadView>();
    let under = o.vcx.read(|cx| under.read(cx).children(cx));
    let at = under.iter().position(|t| *t == child).expect("listed");
    pump_until(&mut o.vcx, "the child tasks are one row", |vcx| {
        bounds(vcx, "task-children").is_some()
    });
    let row = leak(format!("task-child-{at}"));
    assert!(bounds(&mut o.vcx, row).is_none());
    click(&mut o.vcx, "task-children");
    pump_until(&mut o.vcx, "the child tasks are listed", |vcx| {
        bounds(vcx, row).is_some()
    });
    click(&mut o.vcx, row);
    assert_eq!(o.item(), Some(Item::Task(child)));
    pump(&mut o.vcx);
    click(&mut o.vcx, "task-parent");
    assert_eq!(o.item(), Some(Item::Task(parent)));
    o.follow(tabs::Open::Task(top));
    pump(&mut o.vcx);
    click(&mut o.vcx, "task-parent");
    assert_eq!(o.tab(), Some(tabs::Tab::Tasks));
}

#[test]
fn an_authors_name_in_a_task_opens_that_agents_thread() {
    use x100_client::roadmap::Who;
    let mut o = settled();
    let (_, task) = product(&o);
    o.follow(tabs::Open::Task(task));
    let thread = o.view::<ThreadView>();
    let authors: Vec<_> = o.vcx.read(|cx| {
        let entries = &thread.read(cx).shown().unwrap().entries;
        entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match e.who {
                Who::Agent { id, .. } => Some((leak(format!("author-{i}")), id)),
                _ => None,
            })
            .collect()
    });
    let mut drawn = None;
    pump_until(&mut o.vcx, "an agent's name is drawn", |vcx| {
        drawn = authors
            .iter()
            .copied()
            .find(|(name, _)| bounds(vcx, name).is_some());
        drawn.is_some()
    });
    let (name, agent) = drawn.unwrap();
    click(&mut o.vcx, name);
    let run = o.state().latest_run(agent).unwrap().run.id;
    assert_eq!(o.item(), Some(Item::Run(ThreadKey::run(agent, run))));
}

#[test]
fn a_tasks_run_opens_in_its_own_tab_and_keeps_that_run_as_it_is_scrolled() {
    let mut o = settled();
    let p = o.state();
    let project_lead = p.project().unwrap().lead;
    let task = p
        .current_task(project_lead)
        .expect("the project lead's task")
        .task
        .id;
    o.follow(tabs::Open::Task(task));
    let thread = o.view::<ThreadView>();
    pump_until(&mut o.vcx, "the task's runs are listed", |vcx| {
        vcx.read(|cx| {
            let runs = thread.read(cx).runs();
            runs.iter().any(|k| k.agent == project_lead)
        })
    });
    let key = o
        .vcx
        .read(|cx| thread.read(cx).runs())
        .into_iter()
        .find(|k| k.agent == project_lead)
        .unwrap();
    let nth = o
        .vcx
        .read(|cx| thread.read(cx).runs())
        .iter()
        .position(|k| *k == key)
        .unwrap();
    click(&mut o.vcx, leak(format!("task-run-{nth}")));
    pump_until(&mut o.vcx, "the project lead's thread is shown", |vcx| {
        bounds(vcx, "thread-list-run").is_some()
    });
    assert_eq!(o.item(), Some(Item::Run(key.clone())));
    assert_eq!(o.items(), [Item::Task(task), Item::Run(key.clone())]);

    let pane = o
        .view::<RunView>()
        .read_with(&o.vcx, |r, _| r.pane().clone());
    for lines in [-5., 5., -50.] {
        let at = bounds(&mut o.vcx, "thread-list-run").unwrap().center();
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
