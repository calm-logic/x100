use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::process::Command;
use tokio::sync::watch;

use crate::expose::Exposure;
use crate::{CommandLine, Enter, Error, io};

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
    pub command: CommandLine,
    pub log: PathBuf,
    pub running: bool,
    pub exposed: Option<SocketAddr>,
}

#[derive(Debug, Clone)]
struct End {
    code: Option<i32>,
    left: Option<String>,
}

type Ended = Option<End>;

#[derive(Debug, Clone)]
pub struct Exit(watch::Receiver<Ended>);

impl Exit {
    pub async fn wait(self) -> Option<i32> {
        self.end().await?.code
    }

    async fn end(mut self) -> Option<End> {
        self.0.wait_for(Option::is_some).await.ok()?.clone()
    }

    fn ended(&self) -> bool {
        self.0.borrow().is_some()
    }
}

struct Running {
    info: ProcessInfo,
    pid: Option<u32>,
    reaped: Arc<AtomicBool>,
    exit: Exit,
    _exposure: Option<Exposure>,
}

pub(crate) struct Processes {
    logs: PathBuf,
    enter: Arc<dyn Enter>,
    table: Arc<Mutex<(u32, BTreeMap<ProcessId, Running>)>>,
}

pub(crate) const GRACE: Duration = Duration::from_secs(3);

impl Processes {
    pub(crate) fn new(logs: PathBuf, enter: Arc<dyn Enter>) -> Self {
        Self {
            logs,
            enter,
            table: Arc::default(),
        }
    }

    pub(crate) async fn start(
        &self,
        asked: CommandLine,
        wrap: impl FnOnce(ProcessId) -> CommandLine,
        env: &[(String, String)],
        dir: &Path,
        exposure: Option<(SocketAddr, Exposure)>,
    ) -> Result<(ProcessId, Exit), Error> {
        let id = {
            let mut table = self.table.lock().expect("process table");
            table.0 += 1;
            ProcessId(table.0)
        };
        let wrapped = wrap(id);
        let log = self.logs.join(format!("{id}.log"));
        let out = std::fs::File::create(&log).map_err(io(format!("creating {}", log.display())))?;
        let err = out
            .try_clone()
            .map_err(io(format!("opening {}", log.display())))?;
        let starting = x100_core::starting::lasting();
        let mut child = Command::new(&wrapped.program)
            .args(&wrapped.args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(dir)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .kill_on_drop(true)
            .spawn()
            .map_err(io(format!("starting {}", asked.program.display())))?;
        drop(starting);
        let pid = child.id();
        let (ended, rx) = watch::channel(None);
        let exit = Exit(rx);
        let (exposed, exposure) = exposure.unzip();
        let table = Arc::clone(&self.table);
        let enter = Arc::clone(&self.enter);
        let reaped = Arc::new(AtomicBool::new(false));
        let over = Arc::clone(&reaped);
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            over.store(true, Ordering::SeqCst);
            let left = match tokio::task::spawn_blocking(move || enter.finish(id)).await {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e.to_string()),
                Err(e) => Some(e.to_string()),
            };
            if let Some(r) = table.lock().expect("process table").1.get_mut(&id) {
                r._exposure = None;
                r.info.exposed = None;
            }
            let _ = ended.send(Some(End { code, left }));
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
            reaped,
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
        let end = end(running, self.enter.stop_grace()).await;
        match end.and_then(|e| e.left) {
            Some(left) => Err(Error::Left { id, left }),
            None => Ok(()),
        }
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

async fn end(r: Running, grace: Duration) -> Option<End> {
    group(&r, Signal::SIGTERM);
    match tokio::time::timeout(grace, r.exit.clone().end()).await {
        Ok(end) => end,
        Err(_) => {
            group(&r, Signal::SIGKILL);
            r.exit.end().await
        }
    }
}

fn group(r: &Running, signal: Signal) {
    if r.reaped.load(Ordering::SeqCst) {
        return;
    }
    if let Some(pid) = r.pid.and_then(|p| i32::try_from(p).ok()) {
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}
