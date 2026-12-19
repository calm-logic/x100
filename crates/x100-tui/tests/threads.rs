mod common;

use std::collections::BTreeSet;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::id::{AgentId, ProjectId};
use x100_core::thread::ThreadKey;
use x100_tui::app::Tab;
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
  { call = { task = { raise = { title = "Compare A and B", ask = "Compare A and B.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "setup" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Try two strategies", ask = "Try A and B.", attachments = [] } }, effort = "medium" } }, save = "opt" },
  { text = "On it." },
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
  { call = { delegate = { reuse = "{{a.run}}", task = { new = { title = "Strategy B", ask = "Try B.", attachments = [] } }, effort = "low" } }, save = "b" },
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
            name: None,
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
    screen.tui.app.set_tab(Tab::Agents);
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
    fn node(&mut self, title: &str) -> ThreadKey {
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            let p = self.run.caught_up(self.project);
            let found = x100_client::team_view::tree(&p, &Default::default())
                .into_iter()
                .find(|n| n.label == title);
            if let Some(n) = found {
                return n.key();
            }
            assert!(
                std::time::Instant::now() < until,
                "{title} was never listed"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn open_node(&mut self, title: &str) -> ThreadKey {
        let key = self.node(title);
        assert!(self.screen.select(&Target::Run(key.clone())), "{title}");
        self.screen.press(KeyCode::Enter);
        assert_eq!(self.shown(), Some(key.clone()));
        key
    }

    fn shown(&self) -> Option<ThreadKey> {
        let ui = self.screen.tui.app.project_ui()?;
        ui.run().map(|r| r.key.clone())
    }

    fn depth(&self) -> usize {
        self.screen.tui.app.project_ui().map_or(0, |u| u.runs.len())
    }
}

#[test]
fn each_run_of_an_agent_opens_on_its_own_thread_and_its_subagent_opens_over_it() {
    let mut o = started();
    let a = o.node("Strategy A");
    let b = o.node("Strategy B");
    assert_eq!((a.agent, b.agent), (o.optimizer, o.optimizer));
    assert_ne!(a.run, b.run);
    let tree = o.screen.text();
    assert!(tree.contains(&format!("continues {}", a.run)), "{tree}");
    capture("agents-two-runs", &tree);

    o.open_node("Strategy B");
    let text = o.screen.wait_for("Strategy B's run", |s| {
        s.contains("Strategy B is under way.")
    });
    assert!(!text.contains("Strategy A is under way."), "{text}");
    assert!(!text.contains("Runs "), "{text}");
    capture("agent-thread", &text);
    open_folds(&mut o.screen);
    assert!(
        o.screen
            .select(&Target::Subagent(format!("{b}:subagent:toolu_b"))),
        "the subagent's row is inside the run's fold, opened"
    );
    o.screen.press(KeyCode::Enter);
    let child = o.screen.wait_for("the subagent opens over the run", |s| {
        s.contains("The hash is on the email column.")
    });
    capture("thread-subagent", &child);
    assert_eq!(o.depth(), 2);
    assert_eq!(o.shown(), Some(b.child("toolu_b")));
    o.screen.press(KeyCode::Esc);
    assert_eq!(o.shown(), Some(b.clone()));
    o.screen
        .wait_for("the run again", |s| s.contains("Strategy B is under way."));
    o.screen.press(KeyCode::Esc);
    assert_eq!(o.depth(), 0);

    o.open_node("Strategy A");
    let text = o.screen.wait_for("Strategy A's run", |s| {
        s.contains("Strategy A is under way.")
    });
    assert!(!text.contains("Strategy B is under way."), "{text}");
    open_folds(&mut o.screen);
    assert!(
        o.screen
            .select(&Target::Subagent(format!("{a}:subagent:toolu_a")))
    );
    o.screen.press(KeyCode::Enter);
    o.screen.wait_for("its own subagent opens", |s| {
        s.contains("The index is on the id column.")
    });
    o.screen.press(KeyCode::Esc);
    for key in ['k', 'g'] {
        o.screen.press(KeyCode::Char(key));
        assert_eq!(o.shown(), Some(a.clone()));
    }
    o.screen.press(KeyCode::Char('T'));
    o.screen.type_text("Review the current strategy");
    o.screen.press(KeyCode::Enter);
    o.screen.press(KeyCode::Char('t'));
    o.screen
        .wait_for("the run's task received its comment", |s| {
            s.contains("Review the current strategy") && s.contains("Strategy A")
        });
    o.screen.tui.app.set_tab(Tab::Agents);
    assert_eq!(o.shown(), Some(a.clone()));
    o.screen.press(KeyCode::Esc);
    o.open_node("Strategy B");
    o.screen.press(KeyCode::Char('i'));
    o.screen.type_text("Prioritize the index scan");
    o.screen.press(KeyCode::Enter);
    o.screen
        .wait_open("the run received the steering message", |s| {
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
}
