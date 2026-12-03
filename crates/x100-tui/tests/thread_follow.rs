//! A thread in the terminal interface that the daemon refuses or drops while it is read, a
//! thread read paged up while it grows, the way back from a subagent's thread, and a line of runs
//! longer than the screen, against a scripted daemon on a socket.
//!
//! **Decided by the owner, 2026-12-03:** an agent's work is read as a thread. A reader of a
//! thread must not lose it to a failed subscription, and must keep the place read.

mod common;
#[path = "scripted/mod.rs"]
mod scripted;

use std::collections::VecDeque;
use std::sync::Arc;

use common::*;
use ratatui::crossterm::event::KeyCode;
use scripted::{Plan, text, world};
use x100_core::testing::FERNLEAF;
use x100_core::thread::{Capture, ThreadInfo, ThreadKey, ThreadState};
use x100_core::transcript::{Item, SubEnd, SubEvent};
use x100_tui::app::Tab;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

struct Open {
    rt: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
    world: Arc<scripted::World>,
    screen: Screen,
}

fn open(world: scripted::World, width: u16, height: u16) -> Open {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let world = Arc::new(world);
    let client = scripted::start(&rt, &dir, &world);
    let mut screen = screen_on(&client, rt.handle(), Remember::none(), width, height);
    screen.tui.app.open_project(FERNLEAF);
    screen.tui.app.set_tab(Tab::Team);
    screen.tui.app.open_agent(world.agent);
    Open {
        rt,
        _dir: dir,
        world,
        screen,
    }
}

/// How many blocks of the thread shown have arrived.
fn arrived(o: &Open) -> usize {
    o.screen
        .tui
        .app
        .project_ui()
        .and_then(|u| u.agent.as_ref())
        .and_then(|a| a.thread.view())
        .map_or(0, |v| v.blocks.len())
}

fn waits(mut w: scripted::World, key: &ThreadKey, plans: &[Plan]) -> scripted::World {
    w.plans
        .get_mut()
        .unwrap()
        .insert(key.clone(), VecDeque::from(plans.to_vec()));
    w
}

#[test]
fn a_thread_the_daemon_refuses_is_said_to_be_so_and_opened_again() {
    let (mut w, keys) = world(1);
    w.rows
        .insert(keys[0].clone(), vec![text(1, "first"), text(2, "second")]);
    let mut o = open(waits(w, &keys[0], &[Plan::Refuse, Plan::Serve]), 100, 30);
    let shown = o.screen.wait_for("the refusal is said", |s| {
        s.contains("This thread cannot be followed now")
    });
    assert!(!shown.contains("first"), "{shown}");
    // The follow is opened again, and the thread is there with nothing said of the refusal.
    let shown = o
        .screen
        .wait_for("the thread is read", |s| s.contains("second"));
    assert!(shown.contains("first"), "{shown}");
    let shown = o
        .screen
        .wait_for("the notice is gone", |s| !s.contains("cannot be followed"));
    assert!(shown.contains("second"), "{shown}");
}

#[test]
fn a_thread_whose_stream_ends_while_it_is_read_goes_on_from_where_it_reached() {
    let (mut w, keys) = world(1);
    w.rows
        .insert(keys[0].clone(), vec![text(1, "first"), text(2, "second")]);
    // One row, then the connection goes; the daemon then refuses the subscription the client
    // makes again, which ends the stream; the follow opened after that is served.
    let mut o = open(
        waits(w, &keys[0], &[Plan::Cut(1), Plan::Refuse, Plan::Serve]),
        100,
        30,
    );
    let shown = o
        .screen
        .wait_for("the rest is read", |s| s.contains("second"));
    assert_eq!(shown.matches("first").count(), 1, "{shown}");
    let shown = o
        .screen
        .wait_for("the notice is gone", |s| !s.contains("cannot be followed"));
    assert!(
        shown.contains("first") && shown.contains("second"),
        "{shown}"
    );
}

#[test]
fn a_thread_read_paged_up_holds_its_place_as_lines_are_added() {
    let (mut w, keys) = world(1);
    let rows = (1..=80).map(|n| text(n, format!("line {n:02}"))).collect();
    w.rows.insert(keys[0].clone(), rows);
    let mut o = open(w, 100, 20);
    o.screen
        .wait_for("the tail is shown", |s| s.contains("line 80"));
    o.screen.press(KeyCode::PageUp);
    o.screen.press(KeyCode::PageUp);
    let before = o.screen.text();
    assert!(!before.contains("line 80"), "{before}");
    let held = arrived(&o);

    for n in 81..=85 {
        o.world
            .push
            .send((keys[0].clone(), text(n, format!("line {n:02}"))))
            .unwrap();
    }
    let until = std::time::Instant::now() + WAIT;
    while arrived(&o) < held + 5 {
        o.screen.text();
        assert!(std::time::Instant::now() < until, "the rows did not arrive");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let after = o.screen.text();
    assert_eq!(after, before, "what is read moved as lines were added");
    // Back to the end, the new lines are there.
    o.screen.press(KeyCode::End);
    o.screen.press(KeyCode::PageDown);
    o.screen.press(KeyCode::PageDown);
    o.screen.press(KeyCode::PageDown);
    let tail = o.screen.text();
    assert!(tail.contains("line 85"), "{tail}");
    let _ = &o.rt;
}

#[test]
fn back_from_a_short_subagent_thread_is_the_place_left_in_the_long_run() {
    let (mut w, keys) = world(1);
    let run = keys[0].clone();
    let mut rows: Vec<_> = (1..=20).map(|n| text(n, format!("early {n:02}"))).collect();
    rows.push(scripted::row(
        21,
        Item::Subagent {
            call: "toolu_x".into(),
            event: SubEvent::Started {
                kind: Some("Explore".into()),
                description: Some("read the log".into()),
                model: None,
                agent: Some("a1".into()),
            },
        },
    ));
    rows.push(scripted::row(
        22,
        Item::Subagent {
            call: "toolu_x".into(),
            event: SubEvent::Ended {
                how: SubEnd::Completed { summary: None },
            },
        },
    ));
    rows.extend((23..=60).map(|n| text(n, format!("late {n:02}"))));
    w.rows.insert(run.clone(), rows);
    let child = run.child("toolu_x");
    w.infos.push(ThreadInfo {
        key: child.clone(),
        task: None,
        harness: None,
        model: None,
        effort: None,
        started: None,
        ended: None,
        state: ThreadState::Ended,
        how: None,
        entries: 1,
        capture: Capture::Whole,
        kind: Some("Explore".into()),
        description: Some("read the log".into()),
        historical: false,
        terminal: false,
    });
    w.rows.insert(child, vec![text(1, "the log says so")]);
    // Shown again after the way back, the run comes in as a long thread does: part, then the rest.
    let w = waits(w, &run, &[Plan::Serve, Plan::Trickle(5)]);
    let mut o = open(w, 100, 20);
    o.screen
        .wait_for("the tail is shown", |s| s.contains("late 60"));

    // The card is far from the end: selecting it shows it, and that is the place left.
    assert!(o.screen.select(&Target::Subagent("toolu_x".into())));
    let left = o.screen.text();
    assert!(
        left.contains("read the log") && !left.contains("late 60"),
        "{left}"
    );
    o.screen.press(KeyCode::Enter);
    o.screen.wait_for("the subagent's thread is shown", |s| {
        s.contains("the log says so")
    });
    o.screen.press(KeyCode::Esc);
    let back = o
        .screen
        .wait_for("the run is shown again", |s| s.contains("read the log"));
    assert_eq!(back, left, "back is not where the run was left");
    let _ = &o.rt;
}

#[test]
fn the_run_shown_is_always_on_the_line_of_runs() {
    let (w, _keys) = world(6);
    let mut o = open(w, 60, 20);
    // Six runs do not fit a line of sixty columns, and the one shown is on it, whichever it is.
    let shown = o
        .screen
        .wait_for("the runs are listed", |s| s.contains("Runs "));
    assert!(shown.contains("[● 6 "), "{shown}");
    for pressed in 1..=6 {
        o.screen.press(KeyCode::Char(']'));
        let want = (5 + pressed) % 6 + 1;
        let shown = o.screen.wait_for("the next run is shown", |s| {
            s.contains(&format!("[● {want} "))
        });
        let line = shown.lines().find(|l| l.starts_with("Runs")).unwrap();
        assert!(line.chars().count() <= 60, "{line}");
    }
    let _ = &o.rt;
}
