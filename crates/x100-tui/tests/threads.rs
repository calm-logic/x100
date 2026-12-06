//! Threads in the terminal interface, against a real daemon running a script on which one worker
//! serves two tasks at once, each in a driver of its own: the runs it is in, a subagent's thread
//! opened from its card, and messages to the worker and its current task.
//!
//! **Decided by the owner, 2026-12-03:** an agent's work is read as a thread, not as a terminal.

mod common;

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
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Try two strategies" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nTry two strategies." } } },
  { call = { raise_task = { title = "Compare A and B", ask = "Compare A and B.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "setup" },
  { call = { start_task = { task = "{{setup.task}}" } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the strategies.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Try two strategies", ask = "Try A and B.", attachments = [] } }, effort = "medium" } }, save = "opt" },
  { call = { wait = { task = "{{setup.task}}", progress = { note = "Tech is on it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Try two strategies" }
steps = [
  { call = { create_worker = { role = "Optimizer", charter = "Tries one strategy.", manager = false, max_concurrency = 2 } }, save = "w" },
  { call = { delegate = { to = { child = "{{w.agent}}" }, task = { new = { title = "Strategy A", ask = "Try A.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { delegate = { to = { child = "{{w.agent}}" }, task = { new = { title = "Strategy B", ask = "Try B.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Two strategies running.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Optimizer\n", input_contains = "A task for you: Strategy A" }
steps = [
  { thinking = "Weighing index scans against a hash." },
  { child = "toolu_a", start = "Explore", detail = "look at the index" },
  { child = "toolu_a", say = "The index is on the id column." },
  { child = "toolu_a", end = "Found it." },
  { text = "Strategy A is under way." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "A is running.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Optimizer\n", input_contains = "A task for you: Strategy B" }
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

/// The interface on the Optimizer's page once both its drivers are live and have said their piece.
fn started() -> Open {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    // A project on a folder of its own, so it is set up and its chief works at once.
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
        if let Some(a) = p.agents().find(|a| a.role == "Optimizer")
            && a.drivers.len() == 2
            && a.drivers
                .iter()
                .all(|d| p.driver(*d).is_some_and(|r| r.state.is_live()))
        {
            break a.id;
        }
        if std::time::Instant::now() >= until {
            let ceo = p.project().unwrap().ceo;
            let page = run
                .rt
                .block_on(run.client.request(x100_proto::ReadTranscript {
                    project,
                    agent: ceo,
                    after: None,
                    limit: 100,
                }))
                .unwrap();
            let results: Vec<String> = page
                .entries
                .iter()
                .filter_map(|e| match &e.entry.item {
                    x100_core::transcript::Item::ToolResult { output, .. } => Some(output.clone()),
                    _ => None,
                })
                .collect();
            panic!("two live runs: {results:#?}");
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
    /// Opens the agent whose row is selected from the top of the team page, going down the tree.
    fn open_down_to(&mut self, roles: &[&str]) {
        for role in roles {
            let until = std::time::Instant::now() + WAIT;
            loop {
                self.screen.text();
                let id = self
                    .run
                    .caught_up(self.project)
                    .agents()
                    .find(|a| a.role == *role)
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

    /// The thread knows the run that started each of these calls. The first run to arrive makes
    /// `load_history` stop, so the others are waited for here.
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
        self.screen
            .wait_for("the newest run is drawn", |s| s.contains("under way."));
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
    let a = page.find("Strategy A is under way.").unwrap();
    let b = page.find("Strategy B is under way.").unwrap();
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
    // Back on the run nothing holds the view there: a later run is not hidden behind it.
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
        ('m', "agent-memory", "LONG-TERM MEMORY"),
        ('k', "agent-skills", "SHARED SKILLS"),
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
            s.contains("Prioritize the index scan")
        });
    let chief = project.project().unwrap().ceo;
    o.screen.tui.app.open_agent(chief);
    let table = o
        .screen
        .wait_for("chief table", |s| s.contains("Optimizer"));
    capture("agent-chief", &table);
}
