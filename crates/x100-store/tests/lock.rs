//! The single-instance lock within one process. The lock is a POSIX record lock, which belongs to
//! the process (see `db::Lock`), so a second take in the same process must be refused by the
//! store itself, and must not let go of the first while it is refused. The other process is this
//! test binary run again with `HELPER` set: that run tries the daemon's lock in `HELPER`'s
//! directory and says whether it got it. A daemon killed with a child that shares its lock's
//! descriptor is `db::tests`.

#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use x100_store::{Error, open_daemon_log};

const HELPER: &str = "X100_LOCK_TEST_DIR";

/// In a helper run, tries the lock, says how it went and exits; otherwise returns.
fn helper() {
    let Some(dir) = std::env::var_os(HELPER) else {
        return;
    };
    let (_, clock) = common::clock();
    let said = match open_daemon_log(Path::new(&dir), clock) {
        Ok(_) => "opened",
        Err(Error::Locked(_)) => "locked",
        Err(e) => panic!("{e}"),
    };
    println!("\nx100-lock-test: {said}");
    std::process::exit(0);
}

/// This binary run again as a helper for `test`, in `dir`.
fn spawn_helper(test: &str, dir: &Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(HELPER, dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Reads `child`'s stdout until a line starting `x100-lock-test: `, and returns the rest of it.
fn said(out: &mut impl BufRead) -> String {
    let mut line = String::new();
    loop {
        line.clear();
        assert!(
            out.read_line(&mut line).unwrap() > 0,
            "the helper ended without saying anything"
        );
        if let Some(rest) = line.trim().strip_prefix("x100-lock-test: ") {
            return rest.to_owned();
        }
    }
}

/// Whether another process could take the lock in `dir` now.
fn another_process_can_take(test: &str, dir: &Path) -> bool {
    let mut other = spawn_helper(test, dir);
    let mut out = BufReader::new(other.stdout.take().unwrap());
    let answer = said(&mut out);
    assert!(other.wait().unwrap().success());
    match answer.as_str() {
        "opened" => true,
        "locked" => false,
        other => panic!("the helper said {other}"),
    }
}

#[test]
fn a_second_take_in_the_same_process_is_refused_and_leaves_the_first_held() {
    helper();
    const NAME: &str = "a_second_take_in_the_same_process_is_refused_and_leaves_the_first_held";
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let first = open_daemon_log(dir.path(), clock.clone()).unwrap();
    assert!(matches!(
        open_daemon_log(dir.path(), clock.clone()),
        Err(Error::Locked(_))
    ));
    // Refusing the second never closed a descriptor of the file, which would have let go of
    // the first: another process is still refused.
    assert!(!another_process_can_take(NAME, dir.path()));
    drop(first);
    assert!(another_process_can_take(NAME, dir.path()));
    open_daemon_log(dir.path(), clock).expect("taken again once let go");
}
