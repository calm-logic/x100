use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::ProjectId;
use x100_core::run::LeaseState;
use x100_core::time::Clock;
use x100_jobs::Scheduler;
use x100_orch::{Desk, Orchestrator};
use x100_proto::{Cursor, ErrorCode, RpcError, Snapshot};
use x100_store::{DaemonLog, Follow, ProjectStore};
use x100_vault::Vault;

use crate::config::Config;

const RETRY_TICK: Duration = Duration::from_secs(2);

pub struct NewProject {
    pub id: ProjectId,
    pub store: ProjectStore,
}

#[derive(Default)]
struct Projects {
    open: BTreeMap<ProjectId, ProjectStore>,
    watchers: Vec<mpsc::UnboundedSender<NewProject>>,
}

struct ExeIdentity {
    path: PathBuf,
    open: Mutex<std::fs::File>,
    stamp: Stamp,
    same: Mutex<Option<Stamp>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(meta: &std::fs::Metadata) -> Stamp {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Stamp {
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }

    fn same_file(&self, other: &Stamp) -> bool {
        #[cfg(unix)]
        {
            self.dev == other.dev && self.ino == other.ino
        }
        #[cfg(not(unix))]
        {
            let _ = other;
            false
        }
    }
}

impl ExeIdentity {
    fn current() -> Option<Self> {
        Self::at(std::env::current_exe().ok()?)
    }

    fn at(path: PathBuf) -> Option<Self> {
        let open = std::fs::File::open(&path).ok()?;
        let stamp = Stamp::of(&open.metadata().ok()?);
        Some(Self {
            path,
            open: Mutex::new(open),
            stamp,
            same: Mutex::new(None),
        })
    }

    fn replaced_on_disk(&self) -> bool {
        let Ok(meta) = std::fs::metadata(&self.path) else {
            return false;
        };
        let stamp = Stamp::of(&meta);
        if stamp == self.stamp {
            return false;
        }
        if cfg!(target_os = "macos") && self.stamp.same_file(&stamp) {
            return true;
        }
        let mut same = self.same.lock().expect("exe lock");
        if same.as_ref() == Some(&stamp) {
            return false;
        }
        let mut open = self.open.lock().expect("exe lock");
        if same_bytes(&mut open, &self.path) {
            *same = Some(stamp);
            return false;
        }
        true
    }
}

fn same_bytes(open: &mut std::fs::File, path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let (Ok(mut new), Ok(_)) = (std::fs::File::open(path), open.seek(SeekFrom::Start(0))) else {
        return false;
    };
    let (mut x, mut y) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let (Ok(n), Ok(m)) = (read_full(&mut new, &mut y), read_full(&mut *open, &mut x)) else {
            return false;
        };
        if n != m || x[..n] != y[..n] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
    fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            match r.read(&mut buf[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        Ok(filled)
    }
}

pub(crate) struct ConnGuard(Arc<Hub>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Hub {
    pub(crate) creating_project: tokio::sync::Mutex<()>,
    pub config: Config,
    pub clock: Arc<dyn Clock>,
    pub log: DaemonLog,
    pub orch: Orchestrator,
    pub desk: Arc<Desk>,
    projects: Mutex<Projects>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    project_tasks: Mutex<BTreeMap<ProjectId, Vec<JoinHandle<()>>>>,
    schedulers: Mutex<BTreeMap<ProjectId, Scheduler<ProjectState>>>,
    daemon_jobs: Scheduler<DaemonState>,
    pub vault: Vault,
    pub integrations: Arc<x100_integrations::Integrations>,
    checking_sandbox: tokio::sync::Mutex<()>,
    connections: AtomicUsize,
    stop: watch::Sender<bool>,
    pub(crate) gateway: crate::gateway::Gateway,
    pub(crate) computers: crate::computers::Computers,
    exe: Option<ExeIdentity>,
    upgrading: OnceLock<PathBuf>,
}

pub struct Registered {
    pub snapshot: Option<Snapshot>,
    pub added: BTreeMap<ProjectId, ProjectState>,
    pub daemon: Follow<DaemonEvent>,
    pub projects: Vec<(ProjectId, Follow<ProjectEvent>)>,
    pub new_projects: mpsc::UnboundedReceiver<NewProject>,
    pub follows_new: bool,
}

impl Hub {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: Config,
        log: DaemonLog,
        orch: Orchestrator,
        desk: Arc<Desk>,
        daemon_jobs: Scheduler<DaemonState>,
        vault: Vault,
        integrations: Arc<x100_integrations::Integrations>,
        stop: watch::Sender<bool>,
    ) -> Self {
        Self {
            creating_project: tokio::sync::Mutex::new(()),
            clock: Arc::clone(&config.clock),
            config,
            log,
            orch,
            desk,
            projects: Mutex::new(Projects::default()),
            tasks: Mutex::new(Vec::new()),
            project_tasks: Mutex::new(BTreeMap::new()),
            schedulers: Mutex::new(BTreeMap::new()),
            daemon_jobs,
            vault,
            integrations,
            checking_sandbox: tokio::sync::Mutex::new(()),
            connections: AtomicUsize::new(0),
            stop,
            gateway: crate::gateway::Gateway::default(),
            computers: crate::computers::Computers::default(),
            exe: ExeIdentity::current(),
            upgrading: OnceLock::new(),
        }
    }

    pub(crate) async fn check_sandbox_again(&self) -> Option<String> {
        let _checking = self.checking_sandbox.lock().await;
        self.orch.no_sandbox()?;
        let backend = crate::contain::backend_again(&self.config).await;
        if backend.is_ok() {
            eprintln!("x100d: a sandbox can be made on this machine now");
        }
        self.orch.set_backend(backend);
        self.orch.no_sandbox()
    }

    pub(crate) fn track_connection(self: &Arc<Self>) -> ConnGuard {
        self.connections.fetch_add(1, Ordering::SeqCst);
        ConnGuard(Arc::clone(self))
    }

    pub(crate) fn stopping(&self) -> watch::Receiver<bool> {
        self.stop.subscribe()
    }

    pub(crate) fn request_stop(&self) {
        let _ = self.stop.send(true);
    }

    pub(crate) fn is_stale_binary(&self) -> bool {
        self.exe.as_ref().is_some_and(ExeIdentity::replaced_on_disk)
    }

    pub(crate) fn replacement(&self) -> Option<PathBuf> {
        let exe = self.exe.as_ref()?;
        (exe.replaced_on_disk() && exe.path.is_file()).then(|| exe.path.clone())
    }

    pub(crate) fn upgrade(&self, program: PathBuf) {
        let _ = self.upgrading.set(program);
        self.request_stop();
    }

    pub(crate) fn upgrading(&self) -> Option<PathBuf> {
        self.upgrading.get().cloned()
    }

    pub(crate) fn busy_reason(&self) -> Option<String> {
        let others = self.connections.load(Ordering::SeqCst).saturating_sub(1);
        let active_turns: usize = {
            let p = self.projects();
            p.open
                .values()
                .map(|store| {
                    store.log.with_state(|state| {
                        state
                            .leases()
                            .filter(|d| {
                                matches!(
                                    d.state,
                                    LeaseState::Starting
                                        | LeaseState::Running
                                        | LeaseState::Compacting
                                        | LeaseState::HandingOff(_)
                                )
                            })
                            .count()
                    })
                })
                .sum()
        };
        let plural =
            |n: usize, one: &'static str, many: &'static str| if n == 1 { one } else { many };
        match (others, active_turns) {
            (0, 0) => None,
            (c, 0) => Some(format!(
                "{c} other {} connected",
                plural(c, "client", "clients")
            )),
            (0, t) => Some(format!(
                "{t} active agent {} running",
                plural(t, "turn", "turns")
            )),
            (c, t) => Some(format!(
                "{c} other {} connected and {t} active agent {} running",
                plural(c, "client", "clients"),
                plural(t, "turn", "turns")
            )),
        }
    }

    pub fn start_project(&self, id: ProjectId, store: ProjectStore) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let scheduler = Scheduler::new(store.log.clone(), Arc::clone(&self.clock));
        self.orch.attach(id, store.clone(), scheduler.clone());
        self.schedulers
            .lock()
            .expect("schedulers lock")
            .insert(id, scheduler.clone());
        if self.config.fake_clock.is_some() {
            return;
        }
        let clock_task = tokio::spawn(async move {
            if let Err(e) = scheduler.run(tx).await {
                eprintln!("x100d: the job clock of project {id} stopped: {e}");
            }
        });
        let orch = self.orch.clone();
        let feed = tokio::spawn(async move {
            while let Some(fired) = rx.recv().await {
                let job = fired.job.id;
                if let Err(e) = orch.job_fired(id, fired.job, fired.at).await {
                    eprintln!("x100d: job {job} fired and could not be acted on: {e}");
                }
            }
        });
        self.project_tasks
            .lock()
            .expect("project_tasks lock")
            .entry(id)
            .or_default()
            .extend([clock_task, feed]);
    }

    pub fn start_daemon_jobs(&self) {
        if self.config.fake_clock.is_some() {
            return;
        }
        let orch = self.orch.clone();
        let retries = tokio::spawn(async move {
            let mut tick = tokio::time::interval(RETRY_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                orch.retry_blocked().await;
            }
        });
        self.keep(retries);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let scheduler = self.daemon_jobs.clone();
        let clock_task = tokio::spawn(async move {
            if let Err(e) = scheduler.run(tx).await {
                eprintln!("x100d: the daemon's job clock stopped: {e}");
            }
        });
        let orch = self.orch.clone();
        let feed = tokio::spawn(async move {
            while let Some(fired) = rx.recv().await {
                orch.daemon_job_fired(fired.job).await;
            }
        });
        self.tasks
            .lock()
            .expect("tasks lock")
            .extend([clock_task, feed]);
    }

    pub fn keep(&self, task: JoinHandle<()>) {
        self.tasks.lock().expect("tasks lock").push(task);
    }

    pub fn schedulers(&self) -> Vec<(ProjectId, Scheduler<ProjectState>)> {
        self.schedulers
            .lock()
            .expect("schedulers lock")
            .iter()
            .map(|(id, s)| (*id, s.clone()))
            .collect()
    }

    pub fn daemon_jobs(&self) -> Scheduler<DaemonState> {
        self.daemon_jobs.clone()
    }

    pub fn scheduler(&self, id: ProjectId) -> Option<Scheduler<ProjectState>> {
        self.schedulers
            .lock()
            .expect("schedulers lock")
            .get(&id)
            .cloned()
    }

    pub fn stop_tasks(&self) {
        for t in self.tasks.lock().expect("tasks lock").drain(..) {
            t.abort();
        }
        let mut per_project = self.project_tasks.lock().expect("project_tasks lock");
        for (_, tasks) in std::mem::take(&mut *per_project) {
            for t in tasks {
                t.abort();
            }
        }
    }

    pub fn remove_project(&self, id: ProjectId) {
        self.projects().open.remove(&id);
        self.schedulers.lock().expect("schedulers lock").remove(&id);
        if let Some(tasks) = self
            .project_tasks
            .lock()
            .expect("project_tasks lock")
            .remove(&id)
        {
            for t in tasks {
                t.abort();
            }
        }
    }

    fn projects(&self) -> std::sync::MutexGuard<'_, Projects> {
        self.projects.lock().expect("projects lock")
    }

    pub fn project(&self, id: ProjectId) -> Option<ProjectStore> {
        self.projects().open.get(&id).cloned()
    }

    pub fn open_project(&self, id: ProjectId, store: ProjectStore) {
        let mut p = self.projects();
        p.open.insert(id, store.clone());
        p.watchers.retain(|w| {
            w.send(NewProject {
                id,
                store: store.clone(),
            })
            .is_ok()
        });
    }

    pub fn register(
        &self,
        resume: Option<Cursor>,
        only: Option<&BTreeSet<ProjectId>>,
    ) -> Result<Registered, RpcError> {
        let mut p = self.projects();
        let (new_tx, new_projects) = mpsc::unbounded_channel();
        let reject = |m: String| RpcError::new(ErrorCode::Rejected, m);
        let follows_new = only.is_none();
        let wanted = |id: &ProjectId| only.is_none_or(|only| only.contains(id));
        let registered = match resume {
            None => {
                let (daemon_state, daemon) = self.log.snapshot_and_follow();
                let mut snapshot = Snapshot {
                    daemon: daemon_state,
                    projects: BTreeMap::new(),
                };
                let mut follows = Vec::new();
                for (id, store) in p.open.iter().filter(|(id, _)| wanted(id)) {
                    let (state, follow): (ProjectState, _) = store.log.snapshot_and_follow();
                    snapshot.projects.insert(*id, state);
                    follows.push((*id, follow));
                }
                Registered {
                    snapshot: Some(snapshot),
                    added: BTreeMap::new(),
                    daemon,
                    projects: follows,
                    new_projects,
                    follows_new,
                }
            }
            Some(cursor) => {
                if let Some(id) = cursor.projects.keys().find(|id| !p.open.contains_key(id)) {
                    return Err(reject(format!(
                        "the cursor names project {id}, which is not open"
                    )));
                }
                if cursor.daemon > self.log.last() {
                    return Err(reject("the cursor is ahead of the daemon's log".into()));
                }
                let daemon = self
                    .log
                    .follow_after(cursor.daemon)
                    .map_err(|e| crate::methods::store_error(&e))?;
                let mut follows = Vec::new();
                let mut added = BTreeMap::new();
                for (id, store) in p.open.iter().filter(|(id, _)| wanted(id)) {
                    let after = cursor.projects.get(id).copied();
                    if only.is_some() && after.is_none() {
                        let (state, follow) = store.log.snapshot_and_follow();
                        added.insert(*id, state);
                        follows.push((*id, follow));
                        continue;
                    }
                    if after > store.log.last() {
                        return Err(reject(format!("the cursor is ahead of project {id}'s log")));
                    }
                    let follow = store
                        .log
                        .follow_after(after)
                        .map_err(|e| crate::methods::store_error(&e))?;
                    follows.push((*id, follow));
                }
                Registered {
                    snapshot: None,
                    added,
                    daemon,
                    projects: follows,
                    new_projects,
                    follows_new,
                }
            }
        };
        p.watchers.push(new_tx);
        Ok(registered)
    }
}

#[cfg(test)]
mod exe_identity_tests {
    use super::*;
    use std::os::fd::AsRawFd;

    fn installed(path: &std::path::Path, bytes: &[u8]) {
        let copy = path.with_extension("new");
        std::fs::write(&copy, bytes).unwrap();
        std::fs::rename(&copy, path).unwrap();
    }

    fn running(bytes: &[u8]) -> (tempfile::TempDir, PathBuf, ExeIdentity) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x100d");
        std::fs::write(&path, bytes).unwrap();
        let exe = ExeIdentity::at(path.clone()).unwrap();
        (dir, path, exe)
    }

    #[test]
    fn the_same_program_put_in_place_again_is_not_a_replacement() {
        let (_dir, path, exe) = running(b"build one");
        installed(&path, b"build one");
        assert!(!exe.replaced_on_disk());
        assert!(!exe.replaced_on_disk(), "a second look agrees");
    }

    #[test]
    fn another_build_put_in_place_is_a_replacement() {
        let (_dir, path, exe) = running(b"build one");
        installed(&path, b"build two");
        assert!(exe.replaced_on_disk());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_changed_in_place_to_another_length_is_a_replacement() {
        let (_dir, path, exe) = running(b"build one");
        std::fs::write(&path, b"build one, longer").unwrap();
        assert!(exe.replaced_on_disk());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_changed_in_place_at_the_same_length_is_a_replacement_by_its_time() {
        let (_dir, path, exe) = running(b"build one");
        std::fs::write(&path, b"build two").unwrap();
        touch(&path);
        assert!(exe.replaced_on_disk());
    }

    fn touch(path: &std::path::Path) {
        let later =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(later)
            .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_touch_of_the_running_program_is_a_replacement() {
        let (_dir, path, exe) = running(b"build one");
        touch(&path);
        assert!(exe.replaced_on_disk());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_touch_of_the_running_program_is_not_a_replacement_on_linux() {
        let (_dir, path, exe) = running(b"build one");
        touch(&path);
        assert!(!exe.replaced_on_disk());
    }

    #[test]
    fn the_open_program_is_close_on_exec() {
        let (_dir, _path, exe) = running(b"build one");
        let fd = exe.open.lock().unwrap().as_raw_fd();
        let flags = nix::fcntl::fcntl(fd, nix::fcntl::FcntlArg::F_GETFD).unwrap();
        assert!(
            nix::fcntl::FdFlag::from_bits_truncate(flags).contains(nix::fcntl::FdFlag::FD_CLOEXEC)
        );
    }
}
