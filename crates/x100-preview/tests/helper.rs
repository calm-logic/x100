//! The helper's lifetime and conversation, with a shell script standing in for the WebKitGTK
//! helper: it is told its parent window, hears each command as a line, its events reach the app,
//! and dropping the handle stops it, even one that ignores its closed input.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use x100_preview::{Command, Event, Helper, Page, Rect};

const WAIT: Duration = Duration::from_secs(10);

/// A helper that logs its arguments and every line it hears to `log`, answers a load with a page
/// event, and logs "eof" when its input closes. With `stubborn` it then carries on regardless, as
/// the same process, so its output stays open until it is killed.
fn fake(dir: &Path, stubborn: bool) -> (PathBuf, PathBuf) {
    let log = dir.join("heard.log");
    let script = dir.join("helper.sh");
    let after = if stubborn { "exec sleep 30" } else { "" };
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
echo "args $*" >> '{log}'
while IFS= read -r line; do
  echo "$line" >> '{log}'
  case "$line" in
    *'"do":"load"'*) echo '{{"event":"page","url":"http://127.0.0.1:9/","can_go_back":false,"loading":false}}' ;;
  esac
done
echo eof >> '{log}'
{after}
"#,
            log = log.display()
        ),
    )
    .unwrap();
    make_executable(&script);
    (script, log)
}

fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn heard_lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_helper_hears_commands_answers_and_stops_when_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (program, log) = fake(dir.path(), false);
    let (tx, rx) = mpsc::channel();
    let mut helper = Helper::start(&program, 4242, move |e| {
        let _ = tx.send(e);
    })
    .expect("the helper starts");

    helper
        .send(&Command::Load {
            url: "http://127.0.0.1:9/".into(),
        })
        .unwrap();
    let rect = Rect {
        x: 1,
        y: 2,
        width: 3,
        height: 4,
    };
    helper.send(&Command::Place(rect)).unwrap();
    assert_eq!(
        rx.recv_timeout(WAIT).expect("an event"),
        Some(Event::Page(Page {
            url: "http://127.0.0.1:9/".into(),
            can_go_back: false,
            loading: false,
        }))
    );
    wait_until("the helper has heard both commands", || {
        heard_lines(&log).len() == 3
    });
    let lines = heard_lines(&log);
    assert_eq!(lines[0], "args --parent 4242");
    assert_eq!(
        serde_json::from_str::<Command>(&lines[2]).unwrap(),
        Command::Place(rect)
    );

    drop(helper);
    assert_eq!(heard_lines(&log).last().map(String::as_str), Some("eof"));
    assert_eq!(
        rx.recv_timeout(WAIT).expect("the end is heard"),
        None,
        "the app hears that the helper ended"
    );
}

#[test]
fn a_helper_that_ignores_its_closed_input_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (program, log) = fake(dir.path(), true);
    let (tx, rx) = mpsc::channel();
    let helper = Helper::start(&program, 1, move |e| {
        let _ = tx.send(e);
    })
    .expect("the helper starts");
    wait_until("the helper is running", || !heard_lines(&log).is_empty());

    let start = Instant::now();
    drop(helper);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "drop gave up waiting and killed it, after {:?}",
        start.elapsed()
    );
    assert_eq!(
        rx.recv_timeout(WAIT).expect("the end is heard"),
        None,
        "its output closed, so the process is gone"
    );
}
