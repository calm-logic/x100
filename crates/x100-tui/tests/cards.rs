mod common;

use std::process::{Command, Stdio};

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_client::waiting;
use x100_core::fold::{Waiting, WaitingKind};
use x100_proto::{CreateProject, PauseProject};
use x100_tui::app::{Tab, Where};
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const X100: &str = env!("CARGO_BIN_EXE_x100");

fn x100(run: &Run, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(X100)
        .arg("--socket")
        .arg(run.daemon.socket())
        .args(args)
        .env_remove("X100_PROJECT")
        .stdin(Stdio::null())
        .output()
        .expect("x100 runs");
    (
        o.status.code().expect("exited"),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn project(run: &Run, name: &str) -> x100_core::id::ProjectId {
    let p = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New { name: name.into() },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&p)?.project().map(|_| ())),
        )
        .unwrap();
    p
}

fn row<'a>(text: &'a str, name: &str) -> &'a str {
    text.lines()
        .find(|l| l.contains(name))
        .unwrap_or_else(|| panic!("no row for {name}:\n{text}"))
}

fn footer(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

fn select_card(screen: &mut Screen, label: &str) -> Waiting {
    let is = |t: &Target| matches!(t, Target::Card(w) if waiting::label(w) == label);
    let until = std::time::Instant::now() + WAIT;
    loop {
        screen.text();
        let selected = screen.tui.app.selected();
        if let Some(Target::Card(w)) = selected.as_ref().filter(|t| is(t)) {
            return *w.clone();
        }
        let width = screen.tui.app.body.0 as usize;
        let page = screen.tui.app.page(width).expect("a project is open");
        let targets: Vec<&Target> = page.targets().into_iter().map(|(_, t)| t).collect();
        let want = targets.iter().position(|t| is(t));
        let at = targets.iter().position(|t| Some(*t) == selected.as_ref());
        assert!(
            std::time::Instant::now() < until && want.is_some(),
            "no open {label} card to select:\n{}",
            page.plain()
        );
        let (want, at) = (want.unwrap(), at.unwrap_or(0));
        for _ in at..want {
            screen.press(KeyCode::Down);
        }
        for _ in want..at {
            screen.press(KeyCode::Up);
        }
    }
}

fn no_needs_you(text: &str) {
    assert!(!text.contains("Needs you"), "{text}");
    assert!(!text.contains("Ctrl-W"), "{text}");
}

#[test]
fn a_pause_is_a_card_in_the_lead_chat_counted_on_the_projects_list_and_alt_r_settles_it() {
    let run = Run::start();
    let first = project(&run, "Orchard");
    let second = project(&run, "Meadow");
    let dir = tempfile::tempdir().unwrap();
    let mut screen = run.tui_sized(Remember::in_dir(Some(dir.path().to_path_buf())), 100, 24);
    let before = screen.text();
    assert!(before.contains("x100 · projects"), "{before}");
    no_needs_you(&before);
    for name in ["Orchard", "Meadow"] {
        assert!(
            !row(&before, name).contains("open"),
            "nothing is open: {before}"
        );
    }
    screen.ctrl('w');
    assert!(matches!(screen.tui.app.at, Where::Projects));
    assert_eq!(screen.text(), before, "Ctrl-W does nothing");

    let (code, out, err) = x100(&run, &["pause", "--project", &second.to_string()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), format!("{second}\tpaused"));
    let text = screen.wait_for("the pause is counted on its row", |t| {
        row(t, "Meadow").ends_with("1 open")
    });
    assert!(!row(&text, "Orchard").contains("open"), "{text}");
    run.rt
        .block_on(run.client.request(PauseProject { project: first }))
        .unwrap();
    let text = screen.wait_for("both are counted", |t| {
        row(t, "Orchard").ends_with("1 open") && row(t, "Meadow").ends_with("1 open")
    });
    no_needs_you(&text);

    let (code, out, err) = x100(&run, &["waiting"]);
    assert_eq!(code, 0, "{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 2, "{out}");
    assert!(
        rows.iter().all(|r| r.split('\t').nth(2) == Some("Paused")),
        "{out}"
    );
    for p in [first, second] {
        assert!(rows.iter().any(|r| r.starts_with(&p.to_string())), "{out}");
    }

    let second_row = text.find("Meadow") > text.find("Orchard");
    for _ in 0..usize::from(second_row) {
        screen.press(KeyCode::Down);
    }
    screen.press(KeyCode::Enter);
    let chat = screen.wait_for("the lead chat draws the card", |t| {
        t.contains("■ Paused") && t.contains("You paused this project")
    });
    assert!(chat.lines().next().unwrap().contains("Meadow"), "{chat}");
    assert!(chat.contains("[Alt+r] Resume"), "{chat}");
    no_needs_you(&chat);
    screen.ctrl('w');
    assert!(
        matches!(screen.tui.app.at, Where::Project(_)),
        "Ctrl-W opens nothing"
    );

    let card = select_card(&mut screen, "Paused");
    assert_eq!(card.kind, WaitingKind::Paused);
    let selected = screen.text();
    assert!(
        footer(&selected).contains("Alt+r resume"),
        "the footer names the card's keys: {selected}"
    );
    screen.alt(KeyCode::Char('r'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            (!s.projects.get(&second)?.is_paused()).then_some(())
        }))
        .expect("Alt+r resumes the project");
    let settled = screen.wait_for("the card says how it was settled", |t| {
        t.contains("Resumed by you")
    });
    assert!(settled.contains("■ Paused"), "{settled}");
    assert!(
        !settled.contains("[Alt+r]"),
        "a settled card has no keys: {settled}"
    );
    assert!(
        screen.tui.app.selected() != Some(Target::Card(Box::new(card))),
        "a settled card is not a target"
    );

    screen.ctrl('o');
    let list = screen.wait_for("the list counts what is still open", |t| {
        t.contains("x100 · projects") && !row(t, "Meadow").contains("open")
    });
    assert!(row(&list, "Orchard").ends_with("1 open"), "{list}");
    capture("projects-count", &list);

    let (code, out, err) = x100(&run, &["resume", "--project", &first.to_string()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), format!("{first}\tresumed"));
    let (_, out, _) = x100(&run, &["waiting"]);
    assert_eq!(out.lines().count(), 0, "left: {out}");
    screen.wait_for("nothing is counted", |t| {
        !row(t, "Orchard").contains("open") && !row(t, "Meadow").contains("open")
    });

    screen.press(KeyCode::Char('X'));
    let asked = screen.text();
    assert!(
        footer(&asked).contains("Press X again to stop every project's work now"),
        "{asked}"
    );
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            s.projects.values().all(|p| !p.is_paused()).then_some(())
        }))
        .expect("one X stops nothing");
    screen.press(KeyCode::Char('X'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            s.projects.values().all(|p| p.is_paused()).then_some(())
        }))
        .expect("X twice on the projects list stops everything");
    screen.wait_for("both are counted again", |t| {
        row(t, "Orchard").ends_with("1 open") && row(t, "Meadow").ends_with("1 open")
    });
}

const WAITS: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "\nKEYS" }
steps = [
  { call = { task = { raise = { title = "KEYS", ask = "KEYS.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { post = { to = "lead", text = "Which one?", attachments = [] } }, save = "q" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nCARRY ON" }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Started.", done = 20 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[test]
fn a_stopped_task_and_a_pause_are_open_cards_beside_a_settled_one_and_their_keys_settle_them() {
    use x100_core::control::StopTarget;
    use x100_core::task::TaskState;

    let run = Run::scripted(WAITS, &[]);
    let id = project(&run, "Project");
    run.rt.block_on(seed_request(&run.client, id));
    run.rt
        .block_on(run.client.send_chat(id, "KEYS", vec![], None))
        .unwrap();
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            let t = p.tasks().find(|t| t.task.title == "KEYS")?;
            let lead = p.project()?.lead;
            let held = matches!(&t.state, TaskState::Pending(a) if a.assignee == lead);
            (held && !p.agent(lead)?.waits.is_empty()).then_some(())
        }))
        .expect("the raised task is Pending with the project lead until its next turn");
    run.rt
        .block_on(run.client.send_chat(id, "CARRY ON", vec![], None))
        .unwrap();
    let task = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            let t = p.tasks().find(|t| t.task.title == "KEYS")?;
            let waits = p.agent(p.project()?.lead)?.waits.len();
            (matches!(t.state, TaskState::InProgress(_)) && waits > 0).then_some(t.task.id)
        }))
        .expect("the project lead waits on its task");
    let mut screen = run.tui_sized(Remember::none(), 120, 50);
    screen.tui.app.open_project(id);
    screen.tui.app.set_tab(Tab::Tasks);
    screen.text();

    screen.press(KeyCode::Char('P'));
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&id)?.is_paused().then_some(())),
        )
        .expect("P pauses");
    screen.wait_for("the title says so", |t| t.contains("Paused"));
    screen.press(KeyCode::Char('P'));
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| (!s.projects.get(&id)?.is_paused()).then_some(())),
        )
        .expect("P again resumes");

    assert!(screen.select(&Target::Task(task)), "the task is listed");
    screen.press(KeyCode::Char('S'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            s.projects.get(&id)?.stop_covering(task).map(|_| ())
        }))
        .expect("S stops the task");
    screen.wait_for("the row says stopped", |t| {
        t.lines()
            .any(|l| l.contains("KEYS") && l.contains("Stopped"))
    });
    screen.press(KeyCode::Char('P'));
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&id)?.is_paused().then_some(())),
        )
        .expect("P pauses again");

    screen.tui.app.set_tab(Tab::Chat);
    let chat = screen.wait_for("two open cards and a settled one", |t| {
        t.contains("Resumed by you") && t.contains("You stopped") && t.contains("[Alt+s]")
    });
    no_needs_you(&chat);
    assert_eq!(chat.matches("■ Paused").count(), 2, "{chat}");
    assert!(chat.contains("■ Stopped"), "{chat}");
    assert_eq!(chat.matches("[Alt+r] Resume").count(), 1, "{chat}");
    assert!(chat.contains("[Alt+s] Start again"), "{chat}");
    let settled_at = chat.find("Resumed by you").unwrap();
    let stopped_at = chat.find("■ Stopped").unwrap();
    assert!(
        settled_at < stopped_at,
        "cards keep the thread's time order: {chat}"
    );

    let stopped = select_card(&mut screen, "Stopped");
    assert_eq!(
        stopped.kind,
        WaitingKind::Stopped {
            target: StopTarget::Task(task)
        }
    );
    let selected = screen.text();
    assert!(
        footer(&selected).contains("Alt+s start again"),
        "{selected}"
    );
    capture("cards", &selected);
    screen.alt(KeyCode::Char('r'));
    screen.alt(KeyCode::Char('a'));
    screen.alt(KeyCode::Char('s'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            p.stops()
                .get(&StopTarget::Task(task))
                .is_none()
                .then_some(())
        }))
        .expect("Alt+s starts the task again");
    let text = screen.wait_for("the stopped card is settled", |t| {
        t.contains("Started again by you")
    });
    assert!(!text.contains("[Alt+s]"), "{text}");
    assert!(
        run.client.project(id).unwrap().is_paused(),
        "a key the card does not offer does nothing: Alt+r on the stopped card resumed nothing"
    );

    select_card(&mut screen, "Paused");
    screen.alt(KeyCode::Char('R'));
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| (!s.projects.get(&id)?.is_paused()).then_some(())),
        )
        .expect("Alt+R resumes too");
    let text = screen.wait_for("every card is settled", |t| {
        t.matches("Resumed by you").count() == 2
    });
    assert!(!text.contains("[Alt+"), "{text}");
}

const SPEND: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [
  { usage = { input = 10, output = 5, cost_micros = 2000000 } },
  { text = "Spent." },
]
"#;

#[test]
fn enter_on_a_budget_card_opens_the_budget_and_raising_it_settles_the_card() {
    use x100_core::money::Money;
    use x100_core::project::SettingChange;

    let run = Run::scripted(SPEND, &[]);
    let id = project(&run, "Project");
    run.rt
        .block_on(run.client.request(x100_proto::ChangeProjectSetting {
            project: id,
            change: SettingChange::Budget(Money::from_dollars(1)),
        }))
        .unwrap();
    run.rt
        .block_on(run.client.send_chat(id, "Spend it.", vec![], None))
        .unwrap();
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(id);
    let chat = screen.wait_for("the budget card", |t| t.contains("■ Budget reached"));
    assert!(chat.contains("[Enter] Raise the budget"), "{chat}");
    select_card(&mut screen, "Budget reached");
    let selected = screen.text();
    assert!(
        footer(&selected).contains("Enter raise the budget"),
        "{selected}"
    );
    screen.press(KeyCode::Enter);
    assert_eq!(
        screen.tui.app.project_ui().map(|ui| ui.tab),
        Some(Tab::Budget),
        "Enter opens the Budget tab"
    );
    screen.press(KeyCode::Char('b'));
    screen.type_text("50");
    screen.press(KeyCode::Enter);
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            (p.project()?.settings.budget == Money::from_dollars(50)).then_some(())
        }))
        .expect("the budget is raised");
    screen.tui.app.set_tab(Tab::Chat);
    let text = screen.wait_for("the card is settled", |t| {
        t.contains("Budget raised by you")
    });
    assert!(!text.contains("[Enter] Raise the budget"), "{text}");
}

const REFUSED: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [{ fail = "key_refused" }]
"#;

#[test]
fn a_refused_key_is_a_card_only_after_the_daemons_tries_and_offers_no_keys() {
    let run = Run::scripted(REFUSED, &[]);
    let id = project(&run, "Project");
    run.rt
        .block_on(run.client.send_chat(id, "Hello.", vec![], None))
        .unwrap();
    let since = run
        .rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.daemon.blocked().next().map(|(_, b)| b.since)),
        )
        .expect("the harness is blocked");
    let mut screen = run.tui_sized(Remember::none(), 80, 24);
    screen.tui.app.open_project(id);
    let early = screen.text();
    let open = run.rt.block_on(waiting::inbox(&run.client)).unwrap();
    assert!(
        !open
            .iter()
            .any(|(_, w)| matches!(w.kind, WaitingKind::Harness { .. })),
        "not while the daemon tries it: {open:?}"
    );
    assert!(!early.contains("■ Harness"), "{early}");
    run.rt
        .block_on(run.client.request(x100_proto::SetClock {
            at: since + x100_core::harness::KEY_REFUSED_LIMIT,
        }))
        .unwrap();
    let text = screen.wait_for("the harness card", |t| {
        t.contains("■ Harness") && t.contains("cannot be used")
    });
    no_needs_you(&text);
    let card = select_card(&mut screen, "Harness");
    assert!(matches!(card.kind, WaitingKind::Harness { .. }));
    let text = screen.text();
    let foot = footer(&text);
    assert!(foot.chars().count() <= 80, "{foot}");
    assert!(!foot.contains("Alt+"), "a harness card has no keys: {foot}");
    assert!(!foot.contains("try"), "{foot}");
    assert!(
        !text.contains("[Alt+") && !text.contains("[Enter]"),
        "{text}"
    );
}
