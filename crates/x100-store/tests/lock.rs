mod common;

use std::io::{BufRead, BufReader};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use nix::fcntl::{Flock, FlockArg};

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
        let _flock = Flock::lock(file, FlockArg::LockExclusiveNonblock)
            .map_err(|(_, e)| e)
            .expect("flock in helper failed");
        use std::io::Write;
        let stderr = std::io::stderr();
        writeln!(&mut stderr.lock(), "ready").ok();
        stderr.lock().flush().ok();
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
        let lk = nix::libc::flock {
            l_type: nix::libc::F_WRLCK as nix::libc::c_short,
            l_whence: nix::libc::SEEK_SET as nix::libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        let res = nix::fcntl::fcntl(file.as_raw_fd(), nix::fcntl::FcntlArg::F_SETLK(&lk));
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

fn spawn_helper(env: &[(&str, &str)]) -> std::process::Child {
    let exe = std::env::current_exe().expect("current exe");
    let mut cmd = Command::new(&exe);
    for (k, v) in env {
        cmd.env(k, v);
    }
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

#[test]
fn an_inherited_flock_conflicts_with_the_daemon_lock_as_each_platform_defines_it() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("daemon.lock");

    let mut holder = spawn_helper(&[("X100_LOCK_FLOCK_HOLDER", lock_path.to_str().unwrap())]);
    wait_ready(&mut holder);

    let (_, clock) = common::clock();
    let result = x100_store::open_daemon_log(dir.path(), clock);

    drop(holder.stdin.take());
    holder.wait().ok();

    if cfg!(target_os = "macos") {
        assert!(
            matches!(result, Err(x100_store::Error::Locked(_))),
            "on macOS flock and F_SETLK share one lock table, so a second daemon must be refused"
        );
    } else {
        result.expect("on Linux an inherited flock does not block F_SETLK, so the daemon opens");
    }
}

#[test]
fn alias_via_symlink_does_not_release_the_original_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("daemon.lock");
    let symlink_path = dir.path().join("alias.lock");

    let (_, clock) = common::clock();
    let _log = x100_store::open_daemon_log(dir.path(), clock).expect("open");

    std::os::unix::fs::symlink(&lock_path, &symlink_path).unwrap();
    std::fs::remove_file(&symlink_path).unwrap();

    assert_eq!(probe_lock(&lock_path), "locked");
    drop(_log);
    assert_eq!(probe_lock(&lock_path), "unlocked");
}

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
