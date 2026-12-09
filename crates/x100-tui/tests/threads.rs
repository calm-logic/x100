mod common;

use std::collections::BTreeSet;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::id::{AgentId, ProjectId};
use x100_tui::app::{AgentMode, Tab};
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const SCRIPT: &str = r##"
[harness]
name = "fake-two-runs"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Try two strategies" }
steps = [
  { call = { raise_task = { title = "Compare A and B", ask = "Compare A and B.", attachments = [], specs = ["specs/request.md#request"] } }, save = "setup" },
  { call = { start_task = { task = "{{setup.task}}" } } },
  { call = { delegate = { name = "Tech", task = { new = { title = "Try two strategies", ask = "Try A and B.", attachments = [] } }, effort = "medium" } }, save = "opt" },
  { call = { wait = { task = "{{setup.task}}", progress = { note = "Tech is on it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Try two strategies" }
steps = [
  { call = { delegate = { name = "Optimizer", task = { new = { title = "Strategy A", ask = "Try A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Strategy A running.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A is measured." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { delegate = { name = "Spare", task = { new = { title = "Strategy B", ask = "Try B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { reassign_task = { task = "{{b.task}}", to = "{{input:From}}" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Strategy B running.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "from the builder" }
repeat = true
steps = [
  { text = "Noted." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "B is running.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Spare\n" }
repeat = true
steps = [
  { text = "Handed on." },
]

[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "A task for you: Strategy A" }
steps = [
  { thinking = "Weighing index scans against a hash." },
  { child = "toolu_a", start = "Explore", detail = "look at the index" },
  { child = "toolu_a", say = "The index is on the id column." },
  { child = "toolu_a", end = "Found it." },
  { text = "Strategy A is under way." },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "A is measured." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "A task for you: Strategy B" }
steps = [
  { child = "toolu_b", start = "Explore", detail = "look at the hash" },
  { child = "toolu_b", say = "The hash is on the email column." },
  { child = "toolu_b", end = "Found it." },
  { text = "Strategy B is under way." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "B is running.", done = 30 } } } },
]
"##;

struct Open {
    run: Run,
    project: ProjectId,
    screen: Screen,
    optimizer: AgentId,
}

fn started() -> Open {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let dir = run.daemon.dir.path().join("projects").join("strategies");
    std::fs::create_dir_all(&dir).expect("the project's folder");
    let project = run
        .rt
        .block_on(run.client.create_project(x100_proto::ProjectSource::Local {
            path: dir.display().to_string(),
        }))
        .expect("a project");
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ())),
        )
        .expect("the client holds it");
    run.rt.block_on(seed_request(&run.client, project));
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Team);
    run.rt
        .block_on(
            run.client
                .send_chat(project, "Try two strategies", vec![], None),
        )
        .expect("the brief is sent");
    let state = |run: &Run| run.caught_up(project);
    let until = std::time::Instant::now() + WAIT;
    let optimizer = loop {
        let p = state(&run);
        if let Some(a) = p.agents().find(|a| a.name == "Optimizer")
            && a.leases.len() == 2
            && a.leases
                .iter()
                .map(|d| d.run)
                .collect::<BTreeSet<_>>()
                .len()
                == 2
            && a.leases
                .last()
                .is_some_and(|d| p.lease(*d).is_some_and(|r| r.state.is_live()))
        {
            break a.id;
        }
        if std::time::Instant::now() >= until {
            let lead = p.project().unwrap().lead;
            let rows = run
                .rt
                .block_on(x100_client::thread_view::read_agent_items(
                    &run.client,
                    project,
                    lead,
                ))
                .unwrap();
            let results: Vec<String> = rows
                .iter()
                .filter_map(|e| match &e.body {
                    x100_core::thread::ItemBody::ToolResult { output, .. } => Some(output.clone()),
                    _ => None,
                })
                .collect();
            panic!("two runs, the second live: {results:#?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    Open {
        run,
        project,
        screen,
        optimizer,
    }
}

impl Open {
    fn open_down_to(&mut self, roles: &[&str]) {
        for role in roles {
            let until = std::time::Instant::now() + WAIT;
            loop {
                self.screen.text();
                let id = self
                    .run
                    .caught_up(self.project)
                    .agents()
                    .find(|a| a.name == *role)
                    .map(|a| a.id);
                if let Some(id) = id
                    && self.screen.select(&Target::Agent(id))
                {
                    self.screen.press(KeyCode::Enter);
                    break;
                }
                assert!(std::time::Instant::now() < until, "{role} was never listed");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    fn path(&self) -> usize {
        self.screen
            .tui
            .app
            .project_ui()
            .and_then(|u| u.agent.as_ref())
            .map_or(0, |a| a.thread.path.len())
    }

    fn wait_for_runs_of(&mut self, calls: &[&str]) {
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            let ui = self.screen.tui.app.project_ui().unwrap();
            let infos = ui.agent.as_ref().unwrap().thread.infos();
            if calls.iter().all(|call| {
                infos
                    .iter()
                    .any(|i| i.key.call.as_ref().is_some_and(|c| c == call))
            }) {
                return;
            }
            assert!(
                std::time::Instant::now() < until,
                "the runs of {calls:?} did not arrive"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn load_history(&mut self) {
        self.screen.wait_for("the newest run is drawn", |s| {
            s.contains("Strategy B is under way.")
        });
        self.screen.press(KeyCode::PageUp);
        self.screen.wait_for("the older run is loaded", |s| {
            s.contains("Strategy A") || s.contains("Strategy B")
        });
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            let ui = self.screen.tui.app.project_ui().unwrap();
            if ui.agent.as_ref().unwrap().thread.infos().iter().any(|i| {
                ui.agent
                    .as_ref()
                    .unwrap()
                    .thread
                    .prior_view(&i.key)
                    .is_some_and(|v| !v.blocks.is_empty())
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "the earlier run did not arrive"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[test]
fn two_runs_share_one_thread_and_an_earlier_card_opens_its_own_child() {
    let mut o = started();
    o.open_down_to(&["Optimizer"]);
    o.load_history();
    o.wait_for_runs_of(&["toolu_a", "toolu_b"]);
    let agent = &o
        .screen
        .tui
        .app
        .project_ui()
        .unwrap()
        .agent
        .as_ref()
        .unwrap();
    assert_eq!(agent.id, o.optimizer);
    assert_eq!(agent.mode, AgentMode::Thread);
    let project = o.run.caught_up(o.project);
    let page = o.screen.tui.app.page(120).unwrap().plain();
    let a = page.find("Strategy A is under way.").expect(&page);
    let b = page.find("Strategy B is under way.").expect(&page);
    let infos = agent.thread.infos();
    let a_key = infos
        .iter()
        .find(|i| i.key.call.as_ref().is_some_and(|call| call == "toolu_a"))
        .unwrap()
        .key
        .parent();
    let b_key = infos
        .iter()
        .find(|i| i.key.call.as_ref().is_some_and(|call| call == "toolu_b"))
        .unwrap()
        .key
        .parent();
    assert_eq!(
        a < b,
        infos.iter().position(|i| i.key == a_key) < infos.iter().position(|i| i.key == b_key)
    );
    assert!(!o.screen.text().contains("Runs "));
    capture("agent-thread", &o.screen.text());
    assert_eq!(o.path(), 0);
    assert!(
        o.screen
            .select(&Target::Subagent(format!("{a_key}:subagent:toolu_a")))
    );
    o.screen.press(KeyCode::Enter);
    let child = o.screen.wait_for("the selected subagent opens", |s| {
        s.contains("The index is on the id column.")
    });
    capture("thread-subagent", &child);
    assert_eq!(o.path(), 1);
    o.screen.press(KeyCode::Esc);
    assert_eq!(o.path(), 0);
    assert!(
        o.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .thread
            .pinned_run()
            .is_none()
    );
    for (key, name, marker) in [
        ('k', "agent-skills", "LIBRARY SKILLS"),
        ('g', "agent-events", "events"),
    ] {
        o.screen.press(KeyCode::Char(key));
        let text = o.screen.wait_for(name, |s| s.contains(marker));
        capture(name, &text);
    }
    o.screen.press(KeyCode::Char('h'));
    o.screen.press(KeyCode::Char('T'));
    o.screen.type_text("Review the current strategy");
    o.screen.press(KeyCode::Enter);
    o.screen.press(KeyCode::Char('t'));
    o.screen
        .wait_for("the current task received its comment", |s| {
            s.contains("Review the current strategy")
        });
    o.screen.tui.app.set_tab(Tab::Team);
    o.screen.tui.app.open_agent(o.optimizer);
    o.screen.press(KeyCode::Char('i'));
    o.screen.type_text("Prioritize the index scan");
    o.screen.press(KeyCode::Enter);
    o.screen
        .wait_for("the agent thread received the steering message", |s| {
            s.contains("Input · A message from the builder.")
        });
    let delivered = o
        .run
        .rt
        .block_on(x100_client::thread_view::read_agent_items(
            &o.run.client,
            o.project,
            o.optimizer,
        ))
        .unwrap();
    assert!(
        delivered.iter().any(|i| matches!(&i.body,
            x100_core::thread::ItemBody::Input { text, .. }
                if text.starts_with("A message from the builder.")
                    && text.contains("Prioritize the index scan"))),
        "{delivered:#?}"
    );
    let project_lead = project.project().unwrap().lead;
    o.screen.tui.app.open_agent(project_lead);
    let table = o
        .screen
        .wait_for("project lead table", |s| s.contains("Optimizer"));
    capture("agent-chief", &table);
}
