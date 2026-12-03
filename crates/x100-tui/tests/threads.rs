//! Threads in the terminal interface, against a real daemon running a script on which one worker
//! serves two tasks at once, each in a driver of its own: the runs it is in, a subagent's thread
//! opened from its card with the way back to the run it came from, and a switch from one run to
//! the other.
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

    /// Switches runs with `key` until the screen holds `text`, at most twice round.
    fn on_the_run_saying(&mut self, text: &str) -> String {
        for key in [']', '[', ']'] {
            let shown = self
                .screen
                .wait_for("the thread is drawn", |s| s.contains("Runs "));
            if shown.contains(text) {
                return shown;
            }
            self.screen.press(KeyCode::Char(key));
            let shown = self.screen.text();
            if shown.contains(text) {
                return shown;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            let shown = self.screen.text();
            if shown.contains(text) {
                return shown;
            }
        }
        panic!("no run says {text:?}:\n{}", self.screen.text());
    }
}

#[test]
fn an_agent_in_two_runs_at_once_switches_between_them() {
    let mut o = started();
    o.open_down_to(&["Tech", "Optimizer"]);
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.agent.as_ref().unwrap().id, o.optimizer);
    assert_eq!(ui.agent.as_ref().unwrap().mode, AgentMode::Thread);

    // Both runs are in the header, both going; one is shown.
    let first = o.screen.wait_for("both runs are in the header", |s| {
        s.contains("● 1 ") && s.contains("● 2 ")
    });
    assert!(
        first.contains("Strategy A") && first.contains("Strategy B"),
        "{first}"
    );

    // Each run's thread is its own task's.
    let a = o.on_the_run_saying("Strategy A is under way.");
    capture("thread-run-a", &a);
    assert!(!a.contains("Strategy B is under way."), "{a}");
    assert!(a.contains("Weighing index scans against a hash."), "{a}");
    // Its subagent is a card with the state it ended in; the foot says nothing is waited on.
    assert!(a.contains("look at the index · Done"), "{a}");
    o.screen.press(KeyCode::Char(']'));
    let b = o.screen.wait_for("the other run is shown", |s| {
        s.contains("Strategy B is under way.")
    });
    assert!(!b.contains("Strategy A is under way."), "{b}");
    assert!(!b.contains("look at the index"), "{b}");
    capture("thread-run-b", &b);
    o.screen.press(KeyCode::Char('['));
    o.screen.wait_for("the first run is shown again", |s| {
        s.contains("Strategy A is under way.")
    });
}

#[test]
fn a_subagents_thread_opens_from_its_card_and_escape_returns_to_the_run_it_came_from() {
    let mut o = started();
    o.open_down_to(&["Tech", "Optimizer"]);
    // Which run the view opens on is the newest going. The subagent opened is the other run's, so
    // that going back to "the current run" and going back to the run it came from differ.
    let first = o.screen.wait_for("both runs are in the header", |s| {
        s.contains("● 1 ") && s.contains("● 2 ")
    });
    let (run, card, child) = if first.contains("[● 1 ") {
        (
            "Strategy B is under way.",
            "look at the hash",
            "The hash is on the email column.",
        )
    } else {
        (
            "Strategy A is under way.",
            "look at the index",
            "The index is on the id column.",
        )
    };
    let call = if card.ends_with("hash") {
        "toolu_b"
    } else {
        "toolu_a"
    };
    let other = o.on_the_run_saying(run);
    assert!(other.contains(card), "{other}");
    assert_eq!(o.path(), 0);

    assert!(o.screen.select(&Target::Subagent(call.into())));
    o.screen.press(KeyCode::Enter);
    let shown = o
        .screen
        .wait_for("the subagent's thread is shown", |s| s.contains(child));
    capture("thread-subagent", &shown);
    // Where it is: under its run, with the way back said, and nothing of the run's own thread.
    assert!(shown.contains(&format!("Subagent · {card}")), "{shown}");
    assert!(shown.contains("Esc goes back"), "{shown}");
    assert!(!shown.contains(run), "{shown}");
    assert_eq!(o.path(), 1);

    // Esc is the thread that started it, and that run, not the one the view opened on.
    o.screen.press(KeyCode::Esc);
    let back = o
        .screen
        .wait_for("the run is shown again", |s| s.contains(run));
    assert_eq!(o.path(), 0);
    assert!(!back.contains(child), "{back}");
    // One more Esc is the page of the agent's team, as it was before the thread.
    o.screen.press(KeyCode::Esc);
    assert!(
        o.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .is_none_or(|a| a.id != o.optimizer),
    );
}
