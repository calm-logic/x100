#![cfg(target_os = "macos")]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, gone, running};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use x100_sandbox::{Backend, CommandLine, SandboxSpec, Seatbelt};

const HELPER: &str = env!("CARGO_BIN_EXE_x100d-sandbox");
const FAKE_HARNESS: &str = env!("CARGO_BIN_EXE_x100d-fake-harness");

struct Member(u32);

impl Drop for Member {
    fn drop(&mut self) {
        if running(self.0) {
            let _ = kill(Pid::from_raw(self.0 as i32), Signal::SIGKILL);
        }
    }
}

async fn wait_for_file(path: &Path) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if !text.trim().is_empty() {
            return text;
        }
        assert!(
            Instant::now() < until,
            "{} was never written",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_until_ended(alive: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while alive() {
        assert!(Instant::now() < until, "the sandbox's watcher did not end");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_starts_in_seatbelt_ends_the_leftovers_of_its_folder() {
    leftovers_end_when_a_daemon_starts_in("seatbelt").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_moved_to_another_sandbox_ends_the_leftovers_too() {
    leftovers_end_when_a_daemon_starts_in("bubblewrap").await;
}

async fn leftovers_end_when_a_daemon_starts_in(kind: &str) {
    let env = Env::new();
    let work = env.dir.path().join("leftover-work");
    std::fs::create_dir_all(&work).unwrap();
    let spec = SandboxSpec {
        name: "leftover".into(),
        dir: env.data.join("sb/leftover"),
        worktree: work.clone(),
        programs: Vec::new(),
        paths: Vec::new(),
        endpoints: Vec::new(),
        network: false,
    };
    let sandbox = Seatbelt::new(HELPER).create(spec).await.unwrap();
    let pid_file = work.join("member.pid");
    let line = sandbox.wrap().apply(CommandLine {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!("echo $$ > {} && exec sleep 1000", pid_file.display()).into(),
        ],
    });
    let _member = tokio::process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&work)
        .process_group(0)
        .spawn()
        .unwrap();
    let member = Member(wait_for_file(&pid_file).await.trim().parse().unwrap());
    let pid = member.0;
    assert!(running(pid), "the member runs before the daemon starts");

    let watcher = Pid::from_raw(sandbox.anchor() as i32);
    kill(watcher, Signal::SIGKILL).unwrap();
    wait_until_ended(|| sandbox.is_alive()).await;
    drop(sandbox);
    assert!(running(pid), "the leftover outlives its watcher");

    let mut args = env.daemon_args(Path::new(FAKE_HARNESS));
    args.extend(["--sandbox", kind, "--sandbox-helper", HELPER].map(std::ffi::OsString::from));
    let mut daemon = DaemonProc::spawn(args);
    let _client = daemon.client(&env).await;
    gone(&[pid]).await;
}
