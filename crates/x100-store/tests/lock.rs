mod common;

use std::io::{BufRead, BufReader};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use nix::fcntl::{Flock, FlockArg};

// --- Subprocess helper ---
//
// When invoked as the subprocess of a test, this test checks for X100_LOCK_FLOCK_HOLDER
// or X100_LOCK_PROBE, runs the requested helper, and exits. When invoked normally by the
// test harness (no env var set) it is a no-op.
//
// X100_LOCK_FLOCK_HOLDER: open the given path, apply flock(LOCK_EX), signal ready on stderr,
//   wait for stdin to close, exit. Models a child that forked from the daemon and inherits
//   its open-file-description flock.
//
// X100_LOCK_PROBE: try F_SETLK on the given path, print "locked" or "unlocked" to stderr.
//
// Output goes to stderr so the test harness's own stdout ("running 1 test...") does not
// interfere with the parent's read_line call.

#[test]
#[ignore = "subprocess helper for the lock tests"]
fn lock_subprocess_helper() {
    if let Ok(path_str) = std::env::var("X100_LOCK_FLOCK_HOLDER") {
        let path = PathBuf::from(&path_str);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .expect("open lock file");
        // Safe: nix::fcntl::Flock wraps flock(2) without an unsafe block from our code.
        let _flock = Flock::lock(file, FlockArg::LockExclusiveNonblock)
            .map_err(|(_, e)| e)
            .expect("flock in helper failed");
        // Write to stderr: the test harness captures stdout; stderr is piped to the parent.
        use std::io::Write;
        let stderr = std::io::stderr();
        writeln!(&mut stderr.lock(), "ready").ok();
        stderr.lock().flush().ok();
        // Wait: when the main test closes our stdin, we exit, releasing the flock.
        let stdin = std::io::stdin();
        let _ignored = stdin.lock().lines().next();
        std::process::exit(0);
    }

    if let Ok(path_str) = std::env::var("X100_LOCK_PROBE") {
        let path = PathBuf::from(&path_str);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .expect("open lock file");
        // F_SETLK: same mechanism as Lock::take. nix::fcntl::fcntl is a safe function.
        let lk = nix::libc::flock {
            l_type: nix::libc::F_WRLCK as nix::libc::c_short,
            l_whence: nix::libc::SEEK_SET as nix::libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        let res = nix::fcntl::fcntl(file.as_raw_fd(), nix::fcntl::FcntlArg::F_SETLK(&lk));
        // Write to stderr: same reason as above.
        use std::io::Write;
        writeln!(
            std::io::stderr().lock(),
            "{}",
            if res.is_ok() { "unlocked" } else { "locked" }
        )
        .ok();
        std::process::exit(0);
    }
}

// --- Helpers ---

fn spawn_helper(env: &[(&str, &str)]) -> std::process::Child {
    let exe = std::env::current_exe().expect("current exe");
    let mut cmd = Command::new(&exe);
    for (k, v) in env {
        cmd.env(k, v);
    }
    // Helper output goes to stderr; stdout carries only the test harness's own lines.
    cmd.args(["--ignored", "--exact", "lock_subprocess_helper"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn helper subprocess")
}

fn wait_ready(child: &mut std::process::Child) {
    let stderr = child.stderr.take().expect("stderr");
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read helper output");
    assert_eq!(line.trim(), "ready", "helper did not signal ready");
}

fn probe_lock(lock_path: &std::path::Path) -> &'static str {
    let mut child = spawn_helper(&[("X100_LOCK_PROBE", lock_path.to_str().unwrap())]);
    let stderr = child.stderr.take().expect("stderr");
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read probe output");
    child.wait().ok();
    if line.trim() == "locked" {
        "locked"
    } else {
        "unlocked"
    }
}

// --- Tests ---

/// A child process that forked from the daemon inherits its open-file-description flock.
/// That flock must not block the new daemon's lock attempt. `flock(2)` locks are per-OFD,
/// so the child's inherited OFD blocks a new `flock(2)`. `fcntl(2)` POSIX record locks
/// are per-process and not inherited by fork, so the child's OFD does not block `F_SETLK`.
/// This test fails on base (which uses `flock`) and passes on the fix (`F_SETLK`).
#[test]
fn a_lock_held_only_by_a_process_with_an_inherited_flock_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    // The daemon lock lives beside daemon.sqlite; use that path so open_daemon_log opens it.
    let lock_path = dir.path().join("daemon.lock");

    // Start the subprocess: it opens lock_path and applies flock(LOCK_EX), then signals ready.
    let mut holder = spawn_helper(&[("X100_LOCK_FLOCK_HOLDER", lock_path.to_str().unwrap())]);
    wait_ready(&mut holder);

    // With base code (flock in Lock::take): open_daemon_log would fail with Locked, because
    // our flock(LOCK_EX) conflicts with the subprocess's flock(LOCK_EX).
    // With fix (F_SETLK in Lock::take): succeeds, because F_SETLK and flock(2) locks are
    // independent on Linux and do not conflict with each other.
    let (_, clock) = common::clock();
    let result = x100_store::open_daemon_log(dir.path(), clock);

    // Release the holder so the flock is gone before we check the result.
    drop(holder.stdin.take());
    holder.wait().ok();

    result.expect("open_daemon_log must succeed: a child's inherited flock does not block F_SETLK");
}

/// The original lock is not released by an alias attempt: the kernel F_SETLK stays held
/// even after a symlink to the lock file is created and removed.
#[test]
fn alias_via_symlink_does_not_release_the_original_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("daemon.lock");
    let symlink_path = dir.path().join("alias.lock");

    let (_, clock) = common::clock();
    let _log = x100_store::open_daemon_log(dir.path(), clock).expect("open");

    // Create a symlink; the alias guard refuses it in Lock::take.
    std::os::unix::fs::symlink(&lock_path, &symlink_path).unwrap();
    std::fs::remove_file(&symlink_path).unwrap();

    // The kernel F_SETLK must still be held.
    assert_eq!(probe_lock(&lock_path), "locked");
    drop(_log);
    assert_eq!(probe_lock(&lock_path), "unlocked");
}

/// The original lock is not released by an alias attempt via a hard link.
#[test]
fn alias_via_hardlink_does_not_release_the_original_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("daemon.lock");
    let hard_path = dir.path().join("hard.lock");

    let (_, clock) = common::clock();
    let _log = x100_store::open_daemon_log(dir.path(), clock).expect("open");

    std::fs::hard_link(&lock_path, &hard_path).unwrap();
    std::fs::remove_file(&hard_path).unwrap();

    assert_eq!(probe_lock(&lock_path), "locked");
    drop(_log);
    assert_eq!(probe_lock(&lock_path), "unlocked");
}
