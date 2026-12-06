//! An agent's page against a real daemon running the Fernleaf script on the fake clock: opening an
//! agent three levels down shows its thread as it arrives, the thread of a new driver is a run of
//! its own with the change marked, and an agent that runs agents shows its own thread one switch
//! away.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::time::Timestamp;
use x100_proto::SetClock;
use x100_tui::app::{AgentMode, Tab};
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

struct Open {
    run: Run,
    project: x100_core::id::ProjectId,
    screen: Screen,
}

/// The interface open on the Team tab of a new project, whose brief is then sent from another
/// client so the script runs while the interface is open.
fn started() -> Open {
    let run = Run::start();
    let project = run.fernleaf_project();
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Team);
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
        self.state().agents().find(|a| a.role == role).map(|a| a.id)
    }

    fn wait(&mut self, what: &str, done: impl FnMut(&str) -> bool) -> String {
        self.screen.wait_for(what, done)
    }

    /// Selects the row of `role` as soon as it is listed, and opens it.
    fn open(&mut self, role: &str) {
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            if let Some(id) = self.agent(role) {
                let listed = (0..30).find_map(|_| {
                    if self.screen.tui.app.selected() == Some(Target::Agent(id)) {
                        return Some(());
                    }
                    self.screen.press(KeyCode::Down);
                    None
                });
                if listed.is_some() {
                    self.screen.press(KeyCode::Enter);
                    return;
                }
                // Not listed yet where this page is: start from the top and look again.
                self.screen.press(KeyCode::Home);
            }
            assert!(std::time::Instant::now() < until, "{role} was never listed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn output(&mut self) -> String {
        self.screen.text()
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
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.agent.as_ref().unwrap().id, migrations);
    assert_eq!(ui.agent.as_ref().unwrap().mode, AgentMode::Thread);

    // Each different screen seen while the script runs, until Migrations' turn has ended.
    let mut seen: Vec<String> = Vec::new();
    let text = o.wait("Migrations' turn is shown", |s| {
        if seen.last().map(String::as_str) != Some(s) {
            seen.push(s.to_owned());
        }
        s.contains("Turn 1 ended")
    });
    assert!(seen.len() > 1, "the thread arrived in one piece: {seen:#?}");
    shows_trail(&text, &["Lead", "Tech", "Backend", "Migrations"]);
    // The run it is in, what it was given, its call folded to a row, and its turn's end.
    in_order(
        &text,
        &[
            "Write the schema migrations",
            "── Turn 1 started ──",
            "↳ Input",
            "Used 2 tools",
            "◆ x100 · tool report · carried out",
            "── Turn 1 ended ──",
        ],
    );
    // The call is a row that opens: Enter on it shows what it did.
    assert!(!text.contains("migrations/0001.sql\n"), "{text}");
    let opened = open_work(&mut o);
    assert!(opened.contains("migrations/0001.sql"), "{opened}");
}

/// Opens the first folded row of calls on the screen, and says what the screen shows then.
fn open_work(o: &mut Open) -> String {
    let key = work_key(o);
    assert!(o.screen.select(&Target::Fold(key)));
    o.screen.press(KeyCode::Enter);
    o.screen.text()
}

/// The key of the first folded row of calls on the screen.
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

fn shows_trail(text: &str, roles: &[&str]) {
    let trail = roles.join(" > ");
    assert!(text.contains(&trail), "{trail:?} is not on\n{text}");
}

#[test]
fn a_new_drivers_thread_is_a_run_of_its_own_with_the_change_marked() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Research");
    o.wait("Research's first turn is shown", |s| {
        s.contains("Turn 1 ended")
    });

    // An hour on, the job wakes Research on a new driver. Its thread is a run of its own, shown as
    // the current one, with the change of driver marked in it.
    let client = o.run.client.clone();
    o.run
        .rt
        .block_on(client.request(SetClock {
            at: Timestamp::from_millis(START.as_millis() + HOUR.as_millis() as u64),
        }))
        .expect("the clock moves");
    o.run.settle(o.project);
    let after = o.wait("the second driver's turn is shown", |s| {
        s.contains("A new driver took over") && s.contains("Turn 1 ended")
    });
    assert!(after.contains("A new driver took over"), "{after}");
    assert!(!after.contains("Runs "));
    // Its report is a call, a row that opens to what it said.
    let opened = open_work(&mut o);
    assert!(opened.contains("Two of three price per seat."), "{opened}");
    o.screen.press(KeyCode::PageUp);
    o.wait("the first run has been read", |s| {
        s.contains("Research competitors")
    });
    let page = o.screen.tui.app.page(160).unwrap().plain();
    assert!(page.contains("A new driver took over"));
}

#[test]
fn an_agent_that_runs_agents_opens_on_its_own_thread() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Product");
    let tech = o.agent("Product").unwrap();
    let text = o.output();
    // Its page lists the agents it runs.
    assert_eq!(
        o.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .mode,
        AgentMode::Thread
    );
    shows_trail(&text, &["Lead", "Product"]);
    let text = o.wait("Product's own thread", |s| {
        s.contains("↳ Input") && s.contains("Turn 1 ended")
    });
    // What x100 did about its calls stands in the thread, and its calls are rows that open.
    assert!(
        text.contains("◆ x100 · tool delegate") && text.contains("◆ x100 · tool comment"),
        "{text}"
    );
    assert!(text.contains("›_ Used "), "{text}");
    // Waits and jobs, from the same state.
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
    // Esc comes back to where the builder was.
    o.screen.press(KeyCode::Esc);
    assert!(o.screen.tui.app.project_ui().unwrap().agent.is_none());
}

#[test]
fn a_drivers_work_is_handed_on_when_the_builder_replaces_or_stops_it() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Research");
    let research = o.agent("Research").unwrap();
    let drivers = |o: &Open| o.state().agent(research).unwrap().drivers.clone();
    let before = drivers(&o);
    assert_eq!(before.len(), 1);

    // `r` on the agent's page replaces its driver. Research is waiting on a job, so the first
    // driver ends and the next starts when the job wakes it, as a run of its own with the change
    // marked.
    let first = before[0];
    o.screen.press(KeyCode::Char('r'));
    let client = o.run.client.clone();
    let project = o.project;
    o.wait("the first driver has ended", |_| {
        !client
            .project(project)
            .unwrap()
            .driver(first)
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
        s.contains("A new driver took over") && s.contains("Turn 1 ended")
    });
    let opened = open_work(&mut o);
    assert!(opened.contains("Two of three price per seat."), "{opened}");
    let after = drivers(&o);
    assert_eq!(after.len(), 2, "{text}");
    assert!(o.state().driver(after[1]).unwrap().state.is_live());

    // The drivers list shows it, and `s` stops it: its work goes to a third.
    o.screen.press(KeyCode::Esc);
    o.screen.press(KeyCode::Char('d'));
    let text = o.screen.text();
    assert!(
        text.contains("HARNESS") && text.contains("Research"),
        "{text}"
    );
    let live = after[1];
    let row = (0..12).find_map(|_| {
        if o.screen.tui.app.selected() == Some(Target::Driver(live)) {
            return Some(());
        }
        o.screen.press(KeyCode::Down);
        None
    });
    assert!(row.is_some(), "the live driver is listed");
    o.screen.press(KeyCode::Char('s'));
    let (client, project) = (o.run.client.clone(), o.project);
    o.wait("the driver has stopped", |_| {
        !client
            .project(project)
            .unwrap()
            .driver(live)
            .unwrap()
            .state
            .is_live()
    });
}

#[test]
fn the_skills_and_events_panes_open_by_key_and_no_memory_pane_exists() {
    let mut o = started();
    o.run.settle(o.project);
    o.open("Product");
    let before = o
        .screen
        .tui
        .app
        .project_ui()
        .unwrap()
        .agent
        .as_ref()
        .unwrap()
        .mode;
    o.screen.press(KeyCode::Char('m'));
    assert_eq!(
        o.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .mode,
        before
    );
    let text = o.screen.text();
    assert!(!text.contains("m memory"), "{text}");

    o.screen.press(KeyCode::Char('k'));
    let text = o.wait("the skills are read", |s| !s.contains("Reading skills"));
    assert!(text.contains("LIBRARY SKILLS"), "{text}");

    o.screen.press(KeyCode::Char('g'));
    assert_eq!(
        o.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .mode,
        AgentMode::Events
    );
    // Reflect now is a task for the CEO: the daemon refuses while the CEO holds the builder's.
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
    // Finished work is shown on request.
    o.screen.press(KeyCode::Char('f'));
    let tasks = o.screen.text();
    assert!(
        o.screen.select(&Target::Task(task)),
        "the task is listed:\n{tasks}"
    );
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the task's runs are listed", |s| s.contains("RUNS"));
    assert!(text.contains("Run 1 · Migrations · "), "{text}");

    // Enter on the run is that run's thread on its agent's page.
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
    let shown = o.wait("the thread is shown on the agent's page", |s| {
        s.contains("Lead > Tech > Backend > Migrations") && s.contains("↳ Input")
    });
    assert!(shown.contains("Write the schema migrations"), "{shown}");
    assert!(!shown.contains("Runs "), "{shown}");
    let ui = o.screen.tui.app.project_ui().unwrap();
    assert_eq!(ui.tab, Tab::Team);
    assert_eq!(ui.agent.as_ref().unwrap().mode, AgentMode::Thread);
}

/// The agent rows of the chief's page as drawn: who, how far in, and whether it is greyed.
fn chief_rows(o: &Open) -> Vec<(AgentId, usize, bool)> {
    let page = o.screen.tui.app.page(120).expect("a page");
    page.items
        .iter()
        .filter_map(|item| match item.target {
            Some(Target::Agent(id)) => {
                let text: String = item.line.spans.iter().map(|s| s.content.as_ref()).collect();
                let indent = text.len() - text.trim_start().len();
                let grey = item
                    .line
                    .spans
                    .iter()
                    .all(|s| s.style == x100_tui::page::DIM);
                Some((id, indent, grey))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_chiefs_page_is_a_table_of_the_working_agents_by_hierarchy_with_one_grey_idle_row() {
    let mut o = started();
    o.run.settle(o.project);
    let p = o.state();
    let chief = p.project().unwrap().ceo;
    o.screen.tui.app.open_agent(chief);

    let (short, more) = x100_client::team_view::hierarchy(&p, false);
    assert!(more, "the script leaves more than one idle agent");
    let drawn = chief_rows(&o);
    assert_eq!(
        drawn.iter().map(|r| r.0).collect::<Vec<_>>(),
        short.iter().map(|r| r.agent).collect::<Vec<_>>()
    );
    // Each row is indented by its depth, and only the idle ones are grey: one of them.
    for ((_, indent, grey), row) in drawn.iter().zip(&short) {
        assert_eq!(*indent, row.depth * 2, "{row:?}");
        assert_eq!(*grey, row.idle);
    }
    assert_eq!(drawn.iter().filter(|r| r.2).count(), 1);
    assert!(
        drawn.iter().any(|r| r.1 > 0),
        "someone is under the chief: {drawn:?}"
    );
    // Nothing above the table but the line of modes: no trail and no head row of the chief.
    assert_eq!(o.screen.tui.app.header(120).len(), 1);

    // The ellipsis row lists every idle agent too, each by its depth.
    assert!(o.screen.select(&Target::IdleAgents));
    o.screen.press(KeyCode::Enter);
    let (all, _) = x100_client::team_view::hierarchy(&p, true);
    let drawn = chief_rows(&o);
    assert_eq!(
        drawn.iter().map(|r| r.0).collect::<Vec<_>>(),
        all.iter().map(|r| r.agent).collect::<Vec<_>>()
    );
    assert!(drawn.iter().filter(|r| r.2).count() >= 2);
    for ((_, indent, _), row) in drawn.iter().zip(&all) {
        assert_eq!(*indent, row.depth * 2);
    }
}
