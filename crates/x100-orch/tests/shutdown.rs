mod common;

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use common::*;
use nix::fcntl::{FcntlArg, OFlag, fcntl};
use nix::sys::stat::Mode;
use x100_core::agent::{AgentState, Waiting};
use x100_core::harness::{HarnessModel, ModelName, ProviderFailure};
use x100_core::id::JobId;
use x100_core::run::{Failure, HandoffCause, LeaseStart, LeaseState, TakeoverCause};

const SCRIPT: &str = r#"
[harness]
name = "fake-shutdown"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting.", done = 0 } } } },
]
"#;

fn hold_the_next_write(part: &std::path::Path) -> (File, usize) {
    nix::unistd::mkfifo(part, Mode::S_IRWXU).expect("a pipe");
    let nonblocking = OFlag::O_NONBLOCK.bits();
    let reader = OpenOptions::new()
        .read(true)
        .custom_flags(nonblocking)
        .open(part)
        .expect("the pipe opens for reading");
    let mut writer = OpenOptions::new()
        .write(true)
        .custom_flags(nonblocking)
        .open(part)
        .expect("the pipe opens for writing");
    let mut filled = 0;
    loop {
        match writer.write(&[b' '; 4096]) {
            Ok(n) => filled += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => panic!("filling the pipe: {e}"),
        }
    }
    fcntl(reader.as_raw_fd(), FcntlArg::F_SETFL(OFlag::empty())).expect("a blocking reader");
    (reader, filled)
}

fn harness_exited(pid_file: &std::path::Path) -> bool {
    let Some(pid) = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok())
    else {
        return false;
    };
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit(") ")
            .next()
            .is_some_and(|rest| rest.starts_with('Z'))
    })
}

fn read_all(mut reader: File) -> (File, Vec<u8>) {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).expect("the pipe reads");
    (reader, bytes)
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_returns_only_once_every_connection_task_has_finished() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Get started.").await;
    w.settle().await;
    let lease = w.state().acting_lease(w.lead).expect("a warm connection");
    let (reader, filled) = hold_the_next_write(&w.dir.path().join("connections.part"));

    let orch = w.orch.clone();
    let mut shutdown = tokio::spawn(async move { orch.shutdown().await });
    let early = tokio::time::timeout(Duration::from_millis(500), &mut shutdown).await;
    assert!(
        early.is_err(),
        "shutdown returned while a connection's task was still writing its process list"
    );
    assert!(
        w.state().lease(lease).unwrap().state.is_live(),
        "the connection's end was recorded before its process was crossed off"
    );

    let (reader, mut written) = tokio::task::spawn_blocking(move || read_all(reader))
        .await
        .unwrap();
    shutdown
        .await
        .expect("shutdown finishes once the write goes through");
    let (_, rest) = tokio::task::spawn_blocking(move || read_all(reader))
        .await
        .unwrap();
    written.extend(rest);
    assert_eq!(
        String::from_utf8_lossy(&written[filled..]),
        "{}",
        "the last process list names no connection"
    );
    assert!(!w.state().lease(lease).unwrap().state.is_live());
    w.assert_log_folds();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crashed_connections_successor_waits_for_its_handoff() {
    let script = r#"
[harness]
name = "fake-stop"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[model]]
model = "fake-max"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Get started." }
steps = [
  { call = { form_team = { team_leads = [{ role = "Dev", charter = "Builds.", effort = { min = "max", max = "max" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "Build", ask = "Build at max effort.", attachments = [] } }, effort = "max" } }, save = "dev" },
  { call = { schedule = { when = { once = { at = 1794389400000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Check the build." } } } }, save = "check" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting to check the build.", done = 25 } } } },
]

[[turn]]
when = { input_contains = "Check the build.", start_pack_contains = "which failed" }
steps = [
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Check it again." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The build is still queued.", done = 25 } } } },
]

[[turn]]
when = { input_contains = "Check the build." }
steps = [{ run = "echo $PPID > harness.pid" }, { text = "checking" }, { crash = 3 }]
"#;
    let w = World::new(Setup::new(script)).await;
    let cool_off = w.daemon.with_state(|s| {
        x100_router::cool_off(
            s,
            HarnessModel {
                harness: w.harnesses[0],
                model: ModelName("fake-max".into()),
            },
            ProviderFailure::RateLimited {
                retry_after: Some(2 * HOUR),
            },
            START,
            JobId::from_u128(1),
        )
    });
    w.daemon.append_all(cool_off).unwrap();
    w.send("Get started.").await;
    w.until("Dev is queued for a connection", |s| {
        s.agents()
            .any(|a| a.role == "Dev" && matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_))))
    })
    .await;
    let lease = w.state().acting_lease(w.lead).expect("a warm connection");
    let (reader, _) = hold_the_next_write(&w.dir.path().join("connections.part"));

    w.clock_to(START + HOUR / 2).await;
    let turns = w.state().lease(lease).unwrap().turns;
    w.until("the lead's check starts", |s| {
        s.lease(lease).unwrap().turns > turns
    })
    .await;
    let pid = x100_store::Git::new(w.project_dir())
        .worktree_path(w.lead)
        .join("harness.pid");
    let started = std::time::Instant::now();
    while !harness_exited(&pid) {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the lead's harness never crashed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let running = w.orch.leases_running(w.project).await;
    assert_eq!(
        w.state().agent(w.lead).unwrap().leases,
        [lease],
        "no successor starts while the crashed connection cleans up"
    );
    let _ = tokio::task::spawn_blocking(move || read_all(reader))
        .await
        .unwrap();
    w.until("the lead's connection failed", |s| {
        matches!(s.lease(lease).unwrap().state, LeaseState::Failed(_))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let leases = &s.agent(w.lead).unwrap().leases;
    assert_eq!(leases.len(), 2);
    assert_eq!(
        (leases[1].run, leases[1].generation),
        (lease.run, lease.generation + 1),
        "the takeover is the same run's next lease generation"
    );
    let why = &s.lease(leases[1]).unwrap().grant.why;
    assert!(
        matches!(why, LeaseStart::Handoff(h) if h.replaces == lease
            && h.cause == HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited { code: Some(3) }))),
        "expected a handoff from {lease}, got {why:?}"
    );
    assert_eq!(
        running,
        Some(1),
        "only the crashed connection is still cleaning up"
    );
    w.finish().await;
}
