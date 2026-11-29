//! The processes a sandbox owns: started outside any driver, so a handoff leaves them running.

use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::process::Command;
use tokio::sync::watch;

use crate::expose::Exposure;
use crate::{CommandLine, Error, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcessId(pub u32);

impl fmt::Display for ProcessId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "p{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub id: ProcessId,
    /// The command as it was asked for, before the sandbox wrapped it.
    pub command: CommandLine,
    /// Its standard output and error, on the host.
    pub log: PathBuf,
    /// False once it has exited by itself. A stopped process is no longer listed.
    pub running: bool,
    /// Where the host reaches the port it was started to serve, while it runs.
    pub exposed: Option<SocketAddr>,
}

/// How a process ended: its exit code, or `None` when a signal ended it. `None` in the channel
/// while it runs.
type Ended = Option<Option<i32>>;

/// Resolves when a process started with [`crate::Sandbox::start_process`] has exited, whether by
/// itself, stopped, or with its sandbox.
#[derive(Debug, Clone)]
pub struct Exit(watch::Receiver<Ended>);

impl Exit {
    /// The exit code, or `None` when a signal ended it.
    pub async fn wait(mut self) -> Option<i32> {
        match self.0.wait_for(Option::is_some).await {
            Ok(ended) => ended.flatten(),
            // The watcher went with the runtime, and the child was killed with it.
            Err(_) => None,
        }
    }

    fn ended(&self) -> bool {
        self.0.borrow().is_some()
    }
}

struct Running {
    info: ProcessInfo,
    /// The leader of the process's group on the host.
    pid: Option<u32>,
    exit: Exit,
    /// Dropping it closes the listener.
    _exposure: Option<Exposure>,
}

pub(crate) struct Processes {
    logs: PathBuf,
    /// How long a process has to end after SIGTERM before it is killed.
    grace: Duration,
    table: Arc<Mutex<(u32, BTreeMap<ProcessId, Running>)>>,
}

/// How long a process has to end after SIGTERM before it is killed, where nothing between it and
/// the host needs longer.
pub(crate) const GRACE: Duration = Duration::from_secs(3);

impl Processes {
    pub(crate) fn new(logs: PathBuf, grace: Duration) -> Self {
        Self {
            logs,
            grace,
            table: Arc::default(),
        }
    }

    /// Starts `wrapped`. The exposure, if any, is already listening; it closes when the process
    /// ends or is stopped.
    pub(crate) async fn start(
        &self,
        asked: CommandLine,
        wrapped: &CommandLine,
        env: &[(String, String)],
        dir: &Path,
        exposure: Option<(SocketAddr, Exposure)>,
    ) -> Result<(ProcessId, Exit), Error> {
        let id = {
            let mut table = self.table.lock().expect("process table");
            table.0 += 1;
            ProcessId(table.0)
        };
        let log = self.logs.join(format!("{id}.log"));
        let out = std::fs::File::create(&log).map_err(io(format!("creating {}", log.display())))?;
        let err = out
            .try_clone()
            .map_err(io(format!("opening {}", log.display())))?;
        let mut child = Command::new(&wrapped.program)
            .args(&wrapped.args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(dir)
            // Its own group, so stopping it reaches the host side of the sandbox's runner.
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .kill_on_drop(true)
            .spawn()
            .map_err(io(format!("starting {}", asked.program.display())))?;
        let pid = child.id();
        let (ended, rx) = watch::channel(None);
        let exit = Exit(rx);
        let (exposed, exposure) = exposure.unzip();
        let table = Arc::clone(&self.table);
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            // The listener closes as the process ends, not when someone next looks.
            if let Some(r) = table.lock().expect("process table").1.get_mut(&id) {
                r._exposure = None;
                r.info.exposed = None;
            }
            let _ = ended.send(Some(code));
        });
        let info = ProcessInfo {
            id,
            command: asked,
            log,
            running: true,
            exposed,
        };
        let running = Running {
            info,
            pid,
            exit: exit.clone(),
            _exposure: exposure,
        };
        self.table
            .lock()
            .expect("process table")
            .1
            .insert(id, running);
        Ok((id, exit))
    }

    pub(crate) fn list(&self) -> Vec<ProcessInfo> {
        let table = self.table.lock().expect("process table");
        table
            .1
            .values()
            .map(|r| ProcessInfo {
                running: !r.exit.ended(),
                ..r.info.clone()
            })
            .collect()
    }

    pub(crate) async fn stop(&self, id: ProcessId) -> Result<(), Error> {
        let running = self
            .table
            .lock()
            .expect("process table")
            .1
            .remove(&id)
            .ok_or(Error::NoProcess(id))?;
        end(running, self.grace).await;
        Ok(())
    }

    pub(crate) async fn stop_all(&self) {
        let all: Vec<Running> = std::mem::take(&mut self.table.lock().expect("process table").1)
            .into_values()
            .collect();
        for r in all {
            group(&r, Signal::SIGKILL);
            r.exit.wait().await;
        }
    }

    pub(crate) fn kill_all(&self) {
        if let Ok(table) = self.table.lock() {
            for r in table.1.values() {
                group(r, Signal::SIGKILL);
            }
        }
    }
}

/// SIGTERM, a grace period, then SIGKILL, to the process's whole group on the host. Inside, the
/// runner ends everything the process started: bubblewrap's process namespace dies with it, and
/// a container's runner has its own stopped and returns once it has ended.
async fn end(r: Running, grace: Duration) {
    group(&r, Signal::SIGTERM);
    if tokio::time::timeout(grace, r.exit.clone().wait())
        .await
        .is_err()
    {
        group(&r, Signal::SIGKILL);
        r.exit.wait().await;
    }
}

fn group(r: &Running, signal: Signal) {
    // Once reaped, its id may belong to someone else.
    if r.exit.ended() {
        return;
    }
    if let Some(pid) = r.pid.and_then(|p| i32::try_from(p).ok()) {
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}
