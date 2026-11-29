//! The container backend's `stop_process`, on a stand-in runtime that runs each container's
//! commands on this machine, so it is checked where no container runtime works. Like Docker and
//! Podman, the stand-in does not end what an `exec` started when that `exec`'s client dies: only
//! the helper's `kill` ends it. That is what let a stopped server go on answering inside its
//! container under load (`container::a_served_port_is_reachable_on_the_hosts_loopback_only`,
//! tsk_01M8JPMGR4WRYFTYBRYBD8MRFG). The containment the real runtime gives is
//! `tests/contract.rs`'s to check; these check only that a stopped process has ended.

#![cfg(target_os = "linux")]

mod common;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::*;
use x100_sandbox::{Backend, Container, Runtime, Sandbox};

/// The stand-in for `docker` or `podman`. `run` starts the anchor here; `exec` starts the
/// helper's `run` in a session of its own, which the client's death does not reach, after the
/// delay in `kill-delay` when it carries a `kill`; `kill` ends what the container holds.
const RUNTIME: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$1" in
run)
    while [ $# -gt 2 ]; do shift; done
    echo $$ > "$here/anchor"
    exec "$1" "$2"
    ;;
exec)
    shift
    while :; do
        case "$1" in
        -i|-t) shift ;;
        -w) cd "$2" || exit 125; shift 2 ;;
        --env-file|-e) shift 2 ;;
        *) break ;;
        esac
    done
    helper=$2
    shift 2
    if [ "$1" = kill ] && [ -f "$here/kill-delay" ]; then sleep "$(cat "$here/kill-delay")"; fi
    setsid "$helper" "$@" < /dev/null &
    echo $! >> "$here/runs"
    wait $!
    ;;
kill)
    for run in $(cat "$here/runs" 2> /dev/null); do kill -TERM "$run" 2> /dev/null; done
    kill -KILL "$(cat "$here/anchor")"
    ;;
*) exit 125 ;;
esac
"#;

struct Rig {
    sandbox: Sandbox,
    runtime: PathBuf,
    work: PathBuf,
    _teardown: Teardown,
    _base: tempfile::TempDir,
}

/// The stand-in's `kill`, when a test ends, so a failed one leaves nothing of its own running.
struct Teardown(PathBuf);

impl Drop for Teardown {
    fn drop(&mut self) {
        let _ = std::process::Command::new(&self.0)
            .arg("kill")
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// The stand-in, written once before either test starts anything: a file still open for writing
/// in a child another thread forks meanwhile cannot be run ("Text file busy").
fn stand_in() -> &'static Path {
    static WRITTEN: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    let (_, program) = WRITTEN.get_or_init(|| {
        let at = scratch();
        let program = at.path().join("runtime");
        std::fs::write(&program, RUNTIME).unwrap();
        std::fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        (at, program)
    });
    program
}

async fn rig(test: &str) -> Option<Rig> {
    installed("setsid")?;
    let base = scratch();
    let runtime = dir(base.path().join("runtime"));
    // Linked, so the stand-in keeps each test's state beside the name it is run by.
    let program = runtime.join("runtime");
    std::os::unix::fs::symlink(stand_in(), &program).unwrap();
    let work = dir(base.path().join("work"));
    let backend = Container::new(
        Runtime {
            program: program.clone(),
            podman: false,
        },
        HELPER,
    );
    let sandbox = backend
        .create(spec(test, base.path(), &work))
        .await
        .unwrap();
    Some(Rig {
        sandbox,
        runtime,
        work,
        _teardown: Teardown(program),
        _base: base,
    })
}

/// Starts `script` as a process of the sandbox, and returns it with the pid of the shell that
/// runs it, once that shell is running. `name` is the process's own among the test's.
async fn start(rig: &Rig, name: &str, script: &str) -> (x100_sandbox::ProcessId, u32) {
    let pid_file = rig.work.join(format!("pid-{name}"));
    let line = sh(&format!("echo $$ > {}; {script}", pid_file.display()));
    let started = rig
        .sandbox
        .start_process(line, base_env(&rig.sandbox), None)
        .await
        .unwrap();
    (started.id, pid_of(&pid_file).await)
}

async fn pid_of(file: &Path) -> u32 {
    let hung = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < hung, "the process never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether `pid` has ended: gone, or a zombie no one has reaped yet.
fn ended(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        Ok(stat) => stat
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')),
    }
}

/// A process that ends when it is told has ended by the time `stop_process` returns, every
/// time: neither the runtime's client dying of the same signal nor the helper returning before
/// the command inside has ended lets it go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_process_has_ended_when_stop_returns() {
    let Some(rig) = rig("stop-ends").await else {
        return;
    };
    for round in 0..10 {
        let (id, pid) = start(&rig, &round.to_string(), "while :; do sleep 0.05; done").await;
        rig.sandbox.stop_process(id).await.unwrap();
        assert!(
            ended(pid),
            "round {round}: the process still runs inside after stop_process returned"
        );
    }
    rig.sandbox.destroy().await.unwrap();
}

/// A runtime slow to carry the stop, as one is under load, and a process that holds out until
/// it is killed, still leave nothing running once `stop_process` returns: the host waits for the
/// helper rather than killing it before the stop has reached inside.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_the_runtime_is_slow_to_carry_still_ends_the_process() {
    let Some(rig) = rig("stop-slow").await else {
        return;
    };
    // Longer than the three seconds the host gave the helper before it killed it.
    std::fs::write(rig.runtime.join("kill-delay"), "4").unwrap();
    let (id, pid) = start(
        &rig,
        "holds-out",
        "trap '' TERM; while :; do sleep 0.05; done",
    )
    .await;
    rig.sandbox.stop_process(id).await.unwrap();
    assert!(
        ended(pid),
        "the process still runs inside after stop_process returned"
    );
    rig.sandbox.destroy().await.unwrap();
}
