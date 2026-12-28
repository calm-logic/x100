use std::path::Path;
use std::process::Stdio;

use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::process::{Child, Command};

use crate::harness::CommandLine;

pub(crate) fn spawn(
    line: &CommandLine,
    env: &[(String, String)],
    dir: &Path,
) -> std::io::Result<Child> {
    let mut command = Command::new(&line.program);
    command
        .args(&line.args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(dir)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let _starting = x100_core::starting::lasting();
    command.spawn()
}

pub(crate) fn signal_group(pgid: u32, signal: Signal) {
    if let Ok(pgid) = i32::try_from(pgid) {
        let _ = killpg(Pid::from_raw(pgid), signal);
    }
}

pub(crate) fn end_group(child: &mut std::process::Child) {
    signal_group(child.id(), Signal::SIGKILL);
    let _ = child.kill();
    let _ = child.wait();
}

pub fn group_is_empty(pgid: u32) -> bool {
    let Ok(pgid) = i32::try_from(pgid) else {
        return true;
    };
    matches!(killpg(Pid::from_raw(pgid), None), Err(Errno::ESRCH))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    pid: u32,
    pgid: u32,
    since: String,
}

pub(crate) async fn descendants(roots: &[u32]) -> Vec<Started> {
    let table = processes().await;
    let mut parents: Vec<u32> = roots.to_vec();
    let mut found: Vec<Started> = Vec::new();
    while let Some(parent) = parents.pop() {
        for (ppid, started) in &table {
            if *ppid == parent && !found.iter().any(|f| f.pid == started.pid) {
                parents.push(started.pid);
                found.push(started.clone());
            }
        }
    }
    found
}

pub(crate) async fn kill_left(started: &[Started]) {
    if started.is_empty() {
        return;
    }
    let now = processes().await;
    for old in started {
        let still = now.iter().any(|(_, p)| p == old);
        if !still {
            continue;
        }
        if old.pgid == old.pid {
            signal_group(old.pid, Signal::SIGKILL);
        }
        if let Ok(pid) = i32::try_from(old.pid) {
            let _ = nix::sys::signal::kill(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }
}

async fn processes() -> Vec<(u32, Started)> {
    let mut ps = tokio::process::Command::new("ps");
    ps.args(["-A", "-o", "pid=,ppid=,pgid=,lstart="])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let started = {
        let _starting = x100_core::starting::brief();
        ps.spawn()
    };
    let Ok(child) = started else {
        return Vec::new();
    };
    let Ok(out) = child.wait_with_output().await else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let pgid = fields.next()?.parse().ok()?;
            let since = fields.collect::<Vec<_>>().join(" ");
            Some((ppid, Started { pid, pgid, since }))
        })
        .collect()
}
