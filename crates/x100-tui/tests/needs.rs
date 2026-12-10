mod common;

use std::process::{Command, Stdio};

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_proto::{CreateProject, PauseProject};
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

fn project(run: &Run) -> x100_core::id::ProjectId {
    let p = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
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

#[test]
fn the_list_spans_projects_marks_what_is_new_and_resumes_from_its_row() {
    let run = Run::start();
    let first = project(&run);
    let second = project(&run);
    let dir = tempfile::tempdir().unwrap();
    let mut screen = run.tui(Remember::in_dir(Some(dir.path().to_path_buf())));
    let text = screen.text();
    assert!(text.contains("Needs you 0"), "{text}");

    let (code, out, err) = x100(&run, &["pause", "--project", &second.to_string()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), format!("{second}\tpaused"));
    screen.wait_for("the pause is counted and marked", |t| {
        t.contains("Needs you 1 *")
    });
    run.rt
        .block_on(run.client.request(PauseProject { project: first }))
        .unwrap();
    screen.wait_for("both are counted", |t| t.contains("Needs you 2 *"));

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

    screen.ctrl('w');
    let text = screen.wait_for("the list is open", |t| t.contains("x100 · Needs you"));
    assert!(
        text.contains("Needs you 2 (Ctrl-W)") || text.contains("2 waiting"),
        "{text}"
    );
    assert!(!text.contains("Needs you 2 *"), "{text}");
    let selected = screen.tui.app.needs.items[screen.tui.app.needs.sel]
        .project
        .expect("a paused project is a project's item");
    screen.press(KeyCode::Char('r'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            (!s.projects.get(&selected)?.is_paused()).then_some(())
        }))
        .expect("the selected project resumes");
    screen.wait_for("one is left", |t| t.contains("1 waiting"));

    let (code, _, err) = x100(
        &run,
        &[
            "stop",
            "task",
            "tsk_01M74XE8PG0000000000000011",
            "--project",
            &first.to_string(),
        ],
    );
    assert_eq!(code, 1);
    assert!(err.contains("no task"), "{err}");
    let other = if selected == first { second } else { first };
    let (code, out, err) = x100(&run, &["resume", "--project", &other.to_string()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), format!("{other}\tresumed"));
    let (_, out, _) = x100(&run, &["waiting"]);
    let left = out.lines().count();
    assert_eq!(left, 0, "left: {out}");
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
fn p_pauses_and_resumes_and_s_stops_the_selected_task_and_starts_it_again() {
    use x100_core::control::StopTarget;
    use x100_core::task::TaskState;
    use x100_tui::app::Tab;
    use x100_tui::page::Target;

    let run = Run::scripted(WAITS, &[]);
    let id = project(&run);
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
        .unwrap_or_else(|_| {
            let p = run.client.project(id).unwrap();
            let tasks: Vec<_> = p
                .tasks()
                .map(|t| (t.task.title.clone(), t.state.name()))
                .collect();
            let leases: Vec<_> = p.leases().map(|d| d.state.clone()).collect();
            let chat: Vec<_> = p.messages().map(|m| m.message.body.clone()).collect();
            panic!("the project lead waits on its task: {tasks:?} {leases:?} {chat:?}")
        });
    let mut screen = run.tui(Remember::none());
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
    let text = screen.wait_for("the row says stopped", |t| {
        t.lines()
            .any(|l| l.contains("KEYS") && l.contains("Stopped"))
    });
    assert!(
        !text
            .lines()
            .any(|l| l.contains("KEYS") && l.contains("In progress")),
        "{text}"
    );
    assert!(screen.select(&Target::Task(task)));
    screen.press(KeyCode::Char('S'));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            p.stops()
                .get(&StopTarget::Task(task))
                .is_none()
                .then_some(())
        }))
        .expect("S again starts it again");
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
fn a_refused_key_is_listed_only_after_the_daemons_tries_and_offers_no_try_again() {
    use x100_core::fold::WaitingKind;

    let run = Run::scripted(REFUSED, &[]);
    let id = project(&run);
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
    screen.ctrl('w');
    let listed = |run: &Run| {
        run.client
            .with_state(|s| x100_client::waiting::Across::default().update(&s.projects, &s.daemon))
            .iter()
            .any(|i| matches!(i.waiting.kind, WaitingKind::Harness { .. }))
    };
    assert!(!listed(&run), "not while the daemon tries it");
    run.rt
        .block_on(run.client.request(x100_proto::SetClock {
            at: since + x100_core::harness::KEY_REFUSED_LIMIT,
        }))
        .unwrap();
    screen.wait_for("the harness is listed", |t| t.contains("cannot be used"));
    let at = screen
        .tui
        .app
        .needs
        .items
        .iter()
        .position(|i| matches!(i.waiting.kind, WaitingKind::Harness { .. }))
        .expect("a harness item");
    for _ in 0..at {
        screen.press(KeyCode::Down);
    }
    let text = screen.wait_for("the footer has the list's keys", |t| {
        t.lines()
            .last()
            .is_some_and(|l| l.starts_with("X stop everything"))
    });
    let footer = text.lines().last().unwrap();
    assert!(footer.chars().count() <= 80, "{footer}");
    assert!(!footer.contains("try"), "{footer}");
    assert!(
        !footer.contains("Enter opens"),
        "a harness is in no project: {footer}"
    );
}
