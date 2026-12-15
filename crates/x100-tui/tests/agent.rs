mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::run::{EndReason, Lease, LeaseState, RetireReason};
use x100_core::thread::ThreadKey;
use x100_core::time::Timestamp;
use x100_proto::SetClock;
use x100_tui::app::Tab;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

struct Open {
    run: Run,
    project: x100_core::id::ProjectId,
    screen: Screen,
}

fn started() -> Open {
    let run = Run::start();
    let project = run.fernleaf_project();
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Agents);
    run.rt
        .block_on(run.client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    Open {
        run,
        project,
        screen,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.run.caught_up(self.project)
    }

    fn agent(&self, role: &str) -> Option<AgentId> {
        self.state().agents().find(|a| a.name == role).map(|a| a.id)
    }

    fn wait(&mut self, what: &str, done: impl FnMut(&str) -> bool) -> String {
        self.screen.wait_open(what, done)
    }

    fn open(&mut self, role: &str) {
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            if let Some(id) = self.agent(role) {
                let listed = (0..30).find_map(|_| {
                    if matches!(self.screen.tui.app.selected(), Some(Target::Run(k)) if k.agent == id) {
                        return Some(());
                    }
                    self.screen.press(KeyCode::Down);
                    None
                });
                if listed.is_some() {
                    self.screen.press(KeyCode::Enter);
                    return;
                }
                self.screen.press(KeyCode::Home);
            }
            assert!(std::time::Instant::now() < until, "{role} was never listed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn output(&mut self) -> String {
        self.screen.text()
    }

    fn shown(&self) -> Option<ThreadKey> {
        let ui = self.screen.tui.app.project_ui()?;
        ui.run().map(|r| r.key.clone())
    }

    fn label(&self, key: &ThreadKey) -> String {
        x100_client::team_view::run_label(&self.state(), key.run).expect("a named run")
    }
}

fn in_order(log: &str, parts: &[&str]) {
    let mut at = 0;
    for part in parts {
        let found = log[at..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} is not where it belongs in\n{log}"));
        at += found + part.len();
    }
}

#[test]
fn an_agent_three_levels_down_shows_its_thread_as_it_arrives() {
    let mut o = started();
    o.open("Migrations");
    let migrations = o.agent("Migrations").unwrap();
    let key = o.shown().expect("a run is open");
    assert_eq!(key.agent, migrations);

    let mut seen: Vec<String> = Vec::new();
    let text = o.wait("Migrations' turn is shown", |s| {
        if seen.last().map(String::as_str) != Some(s) {
            seen.push(s.to_owned());
        }
        turn_shown(s) && s.contains("Used ")
    });
    assert!(seen.len() > 1, "the thread arrived in one piece: {seen:#?}");
    let header = o.screen.tui.app.header(200);
    assert_eq!(header.len(), 1, "{header:?}");
    let line: String = header[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        line.starts_with("Write the schema migrations · T-"),
        "{line}"
    );
    in_order(
        &text,
        &["Write the schema migrations", "↳ Input", "Used 2 tools"],
    );
    assert!(!text.contains("◆ x100 · tool report"), "{text}");
    assert!(!text.contains("Turn 1"), "{text}");
    assert!(!text.contains("migrations/0001.sql\n"), "{text}");
    let opened = open_work(&mut o);
    assert!(opened.contains("migrations/0001.sql"), "{opened}");
}

fn open_work(o: &mut Open) -> String {
    let key = work_key(o);
    assert!(o.screen.select(&Target::Fold(key)));
    o.screen.press(KeyCode::Enter);
    o.screen.text()
}

fn work_key(o: &mut Open) -> String {
    let page = o.screen.tui.app.page(200).expect("a page");
    page.targets()
        .into_iter()
        .rev()
        .find_map(|(_, t)| match t {
            Target::Fold(k) if k.contains(":work:") => Some(k.clone()),
            _ => None,
        })
        .expect("a row of calls")
}

fn turn_shown(s: &str) -> bool {
    s.contains(" · waiting") || s.contains(" · ended")
}

#[test]
fn a_new_connection_carries_on_in_the_runs_thread_with_the_change_marked() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Research");
    o.wait("Research's first turn is shown", turn_shown);

    let client = o.run.client.clone();
    o.run
        .rt
        .block_on(client.request(SetClock {
            at: Timestamp::from_millis(START.as_millis() + HOUR.as_millis() as u64),
        }))
        .expect("the clock moves");
    o.run.settle(o.project);
    let after = o.wait("the second connection's turn is shown", |s| {
        s.contains("A new connection took over") && turn_shown(s)
    });
    assert!(after.contains("A new connection took over"), "{after}");
    assert!(!after.contains("Runs "));
    let opened = open_work(&mut o);
    assert!(opened.contains("Two of three price per seat."), "{opened}");
    o.screen.press(KeyCode::PageUp);
    o.wait("the first run has been read", |s| {
        s.contains("Research competitors")
    });
    let page = o.screen.tui.app.page(160).unwrap().plain();
    assert!(page.contains("A new connection took over"));
}

#[test]
fn an_agent_that_runs_agents_opens_on_its_own_thread() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Product");
    let tech = o.agent("Product").unwrap();
    let key = o.shown().expect("its run is open");
    assert_eq!(key.agent, tech);
    let label = o.label(&key);
    let text = o.wait("its header", |s| s.contains(&label));
    assert!(text.contains(&label), "{text}");
    let text = o.wait("Product's own thread", |s| {
        s.contains("↳ Input") && turn_shown(s)
    });
    assert!(
        !text.contains("◆ x100 · tool delegate") && !text.contains("◆ x100 · tool comment"),
        "{text}"
    );
    assert!(text.contains("›_ Used "), "{text}");
    o.screen.press(KeyCode::Char('w'));
    let text = o.screen.text();
    assert!(
        text.lines().any(|l| l.trim() == "WAITING") && text.contains("JOBS IT SCHEDULED"),
        "{text}"
    );
    let waits: Vec<_> = o
        .state()
        .agent(tech)
        .unwrap()
        .waits
        .values()
        .cloned()
        .collect();
    assert!(!waits.is_empty());
    assert!(
        text.contains(&x100_client::words::moment(waits[0].deadline)),
        "{text}"
    );
    o.screen.press(KeyCode::Esc);
    assert!(o.screen.tui.app.project_ui().unwrap().runs.is_empty());
    let text = o.output();
    assert!(text.contains("Enter opens its thread."), "{text}");
}

#[test]
fn a_crashed_connections_work_is_taken_over_by_its_runs_next_lease() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Research");
    let research = o.agent("Research").unwrap();
    let leases = |o: &Open| o.state().agent(research).unwrap().leases.clone();
    let before = leases(&o);
    assert_eq!(before.len(), 1);

    let first = before[0];
    o.run.daemon.crash(first);
    let client = o.run.client.clone();
    let project = o.project;
    o.wait("the first connection has ended", |_| {
        !client
            .project(project)
            .unwrap()
            .lease(first)
            .unwrap()
            .state
            .is_live()
    });
    let at = Timestamp::from_millis(START.as_millis() + HOUR.as_millis() as u64);
    o.run
        .rt
        .block_on(client.request(SetClock { at }))
        .expect("the clock moves");
    o.run.settle(o.project);
    let text = o.wait("the handoff is marked", |s| {
        s.contains("A new connection took over") && turn_shown(s)
    });
    let opened = open_work(&mut o);
    assert!(opened.contains("Two of three price per seat."), "{opened}");
    let after = leases(&o);
    assert_eq!(after.len(), 2, "{text}");
    assert_eq!(
        after[1],
        Lease {
            run: first.run,
            generation: first.generation + 1
        },
        "the run's next lease took over"
    );
    let task = o.state().current_task(research).map(|t| t.task.id);
    assert_eq!(task, None, "Product accepted Research's report");
    assert_eq!(
        o.state().lease(after[1]).unwrap().state,
        LeaseState::Ended(EndReason::Retired(RetireReason::AssignmentEnded)),
        "the taken-over lease ends with the work it was given"
    );

    o.screen.press(KeyCode::Esc);
    o.screen.press(KeyCode::Char('d'));
    let text = o.screen.text();
    assert!(text.contains("HARNESS"), "{text}");
    let mut listed = false;
    for _ in 0..12 {
        let at = o.screen.tui.app.selected();
        listed |= matches!(at, Some(Target::Lease(l)) if l.run == first.run);
        o.screen.press(KeyCode::Down);
    }
    assert!(!listed, "an ended connection is not listed:\n{text}");
}

#[test]
fn a_run_has_no_skills_events_or_memory_pane_and_reflect_is_asked_from_settings() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Product");
    o.wait("Product's thread", |s| {
        s.contains("↳ Input") && turn_shown(s)
    });
    let before = o.shown();
    for key in ['k', 'g', 'm'] {
        o.screen.press(KeyCode::Char(key));
        assert_eq!(o.shown(), before);
        assert!(
            o.screen
                .tui
                .app
                .project_ui()
                .unwrap()
                .run()
                .is_some_and(|r| !r.waits)
        );
    }
    let text = o.screen.text();
    for gone in ["skills", "events", "memory", "LIBRARY SKILLS"] {
        assert!(!text.contains(gone), "{gone} on\n{text}");
    }
    o.screen.press(KeyCode::Esc);
    o.screen.tui.app.set_tab(Tab::Settings);
    let reflect = (0..40).find_map(|_| {
        if o.screen.tui.app.selected() == Some(Target::Setting(x100_tui::page::Setting::ReflectNow))
        {
            return Some(());
        }
        o.screen.press(KeyCode::Down);
        None
    });
    assert!(reflect.is_some());
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the daemon answers", |s| {
        s.contains("The project lead was asked to reflect")
            || s.lines().last().is_some_and(|l| {
                l.contains("project lead is still working") && !l.contains("Enter changes")
            })
    });
    let held_task = o
        .state()
        .tasks()
        .any(|t| t.task.title.to_lowercase().contains("reflect"));
    assert!(
        held_task == text.contains("The project lead was asked to reflect"),
        "{text}"
    );
}

#[test]
fn a_tasks_thread_lists_its_runs_and_enter_opens_one_on_its_agents_page() {
    let mut o = started();
    o.run.settle(o.project);
    let task = o
        .state()
        .tasks()
        .find(|t| t.task.title == "Write the schema migrations")
        .expect("the task")
        .task
        .id;
    o.screen.tui.app.set_tab(Tab::Tasks);
    o.screen.press(KeyCode::Char('f'));
    let tasks = o.screen.text();
    assert!(
        o.screen.select(&Target::Task(task)),
        "the task is listed:\n{tasks}"
    );
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the task's runs are listed", |s| s.contains("RUNS"));
    assert!(text.contains("Run 1 · Migrations · "), "{text}");

    o.screen.press(KeyCode::Home);
    let found = (0..30).any(|_| {
        o.screen.text();
        if matches!(o.screen.tui.app.selected(), Some(Target::Run(_))) {
            return true;
        }
        o.screen.press(KeyCode::Down);
        false
    });
    assert!(found, "the run is a row that can be selected");
    o.screen.press(KeyCode::Enter);
    let shown = o.wait("the run's thread replaces the task's", |s| {
        s.contains("↳ Input")
    });
    assert!(shown.contains("Write the schema migrations"), "{shown}");
    assert!(!shown.contains("Runs "), "{shown}");
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Agents);
    assert_eq!(ui.runs.len(), 1);
    o.screen.press(KeyCode::Esc);
    let back = o.wait("Esc returns to the task's thread", |s| s.contains("RUNS"));
    assert!(back.contains("Run 1 · Migrations · "), "{back}");
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Tasks);
    assert_eq!(
        ui.open_thread(),
        Some(x100_core::comment::Target::Task(task))
    );
    assert!(ui.runs.is_empty());
}

fn tree_rows(o: &Open) -> Vec<(ThreadKey, usize, String)> {
    let page = o.screen.tui.app.page(120).expect("a page");
    page.items
        .iter()
        .filter_map(|item| match &item.target {
            Some(Target::Run(key)) => {
                let text: String = item.line.spans.iter().map(|s| s.content.as_ref()).collect();
                let dot = text
                    .chars()
                    .take_while(|c| !['●', '○', '◐'].contains(c))
                    .count();
                Some((key.clone(), dot, text))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_agents_tab_is_the_lineage_from_the_lead_named_by_task_and_a_collapsed_node_stays_collapsed()
{
    let mut o = started();
    o.run.settle(o.project);
    o.screen.text();
    let p = o.state();
    let lead = p.project().unwrap().lead;
    let tree = x100_client::team_view::tree(&p, &Default::default());
    let drawn = tree_rows(&o);
    assert_eq!(
        drawn.iter().map(|r| r.0.run).collect::<Vec<_>>(),
        tree.iter().map(|n| n.run).collect::<Vec<_>>()
    );
    assert_eq!(drawn[0].0.agent, lead, "the tree starts at the lead");
    assert_eq!(drawn[0].1, 2, "the lead's chevron is before its dot");
    for ((_, dot, text), node) in drawn.iter().zip(&tree) {
        assert_eq!(*dot, 2 + node.depth * 2, "{node:?}");
        assert!(text.contains(&node.label), "{text:?} names {node:?}");
        if let Some(task) = node.task.and_then(|t| p.task(t)) {
            let review = p.run(node.run).unwrap().run.purpose == x100_core::run::RunPurpose::Review;
            if !review {
                assert_eq!(node.label, task.task.title);
            }
        }
    }
    let tech = o.agent("Tech").unwrap();
    let (parent, _, _) = drawn
        .iter()
        .find(|r| r.0.agent == tech)
        .cloned()
        .expect("Tech's run is listed");
    let below = tree
        .iter()
        .skip_while(|n| n.run != parent.run)
        .skip(1)
        .take_while(|n| n.depth > tree.iter().find(|m| m.run == parent.run).unwrap().depth)
        .count();
    assert!(below > 0, "Tech delegated");

    assert!(o.screen.select(&Target::Run(parent.clone())));
    o.screen.press(KeyCode::Left);
    assert_eq!(tree_rows(&o).len(), drawn.len() - below);
    o.screen.tui.app.set_tab(Tab::Chat);
    o.screen.text();
    o.screen.tui.app.set_tab(Tab::Agents);
    assert_eq!(
        tree_rows(&o).len(),
        drawn.len() - below,
        "the node stays collapsed after a change of tab"
    );
    assert!(o.screen.text().contains("▸ "));
    assert!(o.screen.select(&Target::Run(parent.clone())));
    o.screen.press(KeyCode::Right);
    assert_eq!(tree_rows(&o).len(), drawn.len());

    assert!(o.screen.select(&Target::Run(parent.clone())));
    o.screen.press(KeyCode::Enter);
    assert_eq!(o.shown(), Some(parent.clone()));
    let label = o.label(&parent);
    o.wait("the run's header", |s| s.contains(&label));
    let header = o.screen.tui.app.header(200);
    assert_eq!(header.len(), 1, "{header:?}");
}

fn chat_targets(o: &Open) -> Vec<Target> {
    o.screen
        .tui
        .app
        .page(120)
        .expect("a page")
        .targets()
        .into_iter()
        .map(|(_, t)| t.clone())
        .collect()
}

#[test]
fn a_delegated_row_in_the_chat_replaces_the_view_with_its_run_and_esc_returns() {
    let mut o = started();
    o.run.settle(o.project);
    o.screen.tui.app.set_tab(Tab::Chat);
    let chat = o.wait("the chat", |s| s.contains("Forest greens or ocean blues?"));
    let mut delegated = None;
    let until = std::time::Instant::now() + WAIT;
    while delegated.is_none() {
        open_folds(&mut o.screen);
        delegated = chat_targets(&o).into_iter().find_map(|t| match t {
            Target::Run(k) => Some(k),
            _ => None,
        });
        assert!(
            std::time::Instant::now() < until,
            "no delegated row in\n{chat}"
        );
    }
    let key = delegated.unwrap();
    let label = o.label(&key);
    let row = o.screen.text();
    assert!(o.screen.select(&Target::Run(key.clone())), "{row}");
    let row = o.screen.text();
    assert!(row.contains(&format!("↗ Delegated {label}")), "{row}");
    o.screen.press(KeyCode::Enter);
    assert_eq!(o.shown(), Some(key.clone()));
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Agents);
    let text = o.wait("its thread replaces the chat", |s| {
        s.contains(&label) && s.contains("↳ Input")
    });
    assert!(!text.contains("Forest greens or ocean blues?"), "{text}");
    o.screen.press(KeyCode::Esc);
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Chat);
    assert!(ui.runs.is_empty());
    o.screen.wait_for("the chat is back", |s| {
        s.contains("Forest greens or ocean blues?")
    });
    assert_eq!(o.screen.tui.app.selected(), Some(Target::Run(key)));
}

#[test]
fn runs_opened_one_from_another_are_capped_and_a_tab_key_closes_them() {
    let mut o = started();
    o.run.settle(o.project);
    const TREE: &str = "Each run is named by its task";
    o.wait("the tree", |s| s.contains(TREE));
    let keys: Vec<ThreadKey> = x100_client::team_view::tree(&o.state(), &Default::default())
        .iter()
        .map(|n| n.key())
        .collect();
    assert!(keys.len() >= 2, "{keys:?}");
    let depth = x100_client::team_view::RUN_STACK_DEPTH;
    let opened: Vec<ThreadKey> = keys.iter().cycle().take(depth + 2).cloned().collect();
    for key in &opened {
        o.screen.tui.app.open_run(key.clone());
    }
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.runs.len(), depth);
    assert_eq!(ui.runs[0].from, Tab::Agents, "the way home is kept");
    let kept: Vec<ThreadKey> = ui.runs.iter().map(|r| r.key.clone()).collect();
    assert_eq!(kept, opened[2..]);

    o.screen.press(KeyCode::Char('2'));
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Agents);
    assert!(ui.runs.is_empty());
    o.wait("the Agents key shows the tree", |s| s.contains(TREE));

    o.screen.tui.app.set_tab(Tab::Chat);
    o.screen.tui.app.open_run(keys[1].clone());
    assert_eq!(o.shown(), Some(keys[1].clone()));
    o.screen.press(KeyCode::Char('3'));
    o.screen.press(KeyCode::Char('2'));
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Agents);
    assert!(ui.runs.is_empty());
    o.wait("the tree, not the run", |s| s.contains(TREE));
    o.screen.press(KeyCode::Esc);
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Agents, "Esc stays on the tab");

    o.screen.tui.app.open_run(keys[0].clone());
    o.screen.press(KeyCode::Tab);
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_ne!(ui.tab, Tab::Agents);
    assert!(ui.runs.is_empty());
}

#[test]
fn a_run_or_agent_named_in_a_message_opens_that_runs_thread_and_a_run_with_no_terminal_offers_none()
{
    let mut o = started();
    o.run.settle(o.project);
    let migrations = o.agent("Migrations").unwrap();
    let run = o.state().latest_run(migrations).unwrap().run.id;
    let body = format!("Why did {run} write two files?");
    o.run
        .rt
        .block_on(
            o.run
                .client
                .send_chat(o.project, body.clone(), vec![], None),
        )
        .expect("the message is sent");
    o.screen.tui.app.set_tab(Tab::Chat);
    o.wait("the message is in the chat", |s| {
        s.contains("write two files")
    });
    assert!(o.screen.select(&Target::Message(body)));
    o.screen.press(KeyCode::Enter);
    let key = o.shown().expect("the named run is open");
    assert_eq!((key.agent, key.run), (migrations, run));
    let text = o.wait("its thread", |s| s.contains("↳ Input") && turn_shown(s));
    assert!(!text.contains("raw terminal"), "{text}");
    o.screen.press(KeyCode::Char('R'));
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert!(!ui.run().unwrap().thread.raw_on);
    assert_eq!(
        o.screen.tui.app.notice.as_ref().map(|n| n.text.as_str()),
        Some("This run has no terminal")
    );
    o.screen.press(KeyCode::Esc);
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Chat);
}
