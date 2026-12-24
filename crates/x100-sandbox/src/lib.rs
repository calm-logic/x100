#[cfg(target_os = "macos")]
mod browser;
mod bwrap;
mod container;
mod expose;
mod git;
pub mod helper;
#[cfg(target_os = "macos")]
mod marks;
pub mod memory;
#[cfg(target_os = "macos")]
mod ports;
mod processes;
mod programs;
#[cfg(target_os = "macos")]
mod seatbelt;
pub mod toolchain;
pub mod tunnel;
#[cfg(target_os = "macos")]
mod watcher;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use async_trait::async_trait;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tokio::process::Child;
use tokio::task::JoinHandle;

pub use bwrap::Bubblewrap;
pub use container::{Container, Runtime};
pub use git::{GitPrivate, git_paths, repo_paths};
pub use processes::{Exit, ProcessId, ProcessInfo};
pub use programs::program_paths;
#[cfg(target_os = "macos")]
pub use seatbelt::Seatbelt;
pub use toolchain::Toolchain;
pub use x100_harness::{CommandLine, CommandWrapper};

use expose::Ways;
use processes::Processes;

#[async_trait]
pub trait Backend: Send + Sync {
    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error>;

    fn placing(&self) -> Placing {
        Placing::Bound
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placing {
    #[default]
    Bound,
    InPlace,
}

impl Placing {
    pub fn mount(self, from: impl Into<PathBuf>, at: impl Into<PathBuf>, access: Access) -> Mount {
        match self {
            Placing::Bound => Mount::bound(from, at, access),
            Placing::InPlace => Mount {
                path: from.into(),
                access,
                source: Source::Same,
            },
        }
    }

    pub fn skills(self, skills: x100_skills::Skills) -> x100_skills::Skills {
        match self {
            Placing::Bound => skills,
            Placing::InPlace => skills.assets_in_place(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    pub name: String,
    pub dir: PathBuf,
    pub worktree: PathBuf,
    pub programs: Vec<PathBuf>,
    pub paths: Vec<Mount>,
    pub endpoints: Vec<SocketAddr>,
    pub network: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Same,
    Host(PathBuf),
    Nothing,
    Named,
    Prefix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub path: PathBuf,
    pub access: Access,
    pub source: Source,
}

impl Mount {
    pub fn read_only(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            access: Access::ReadOnly,
            source: Source::Same,
        }
    }

    pub fn read_write(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            access: Access::ReadWrite,
            source: Source::Same,
        }
    }

    pub fn bound(from: impl Into<PathBuf>, at: impl Into<PathBuf>, access: Access) -> Self {
        Self {
            path: at.into(),
            access,
            source: Source::Host(from.into()),
        }
    }

    pub fn named(path: impl Into<PathBuf>, access: Access) -> Self {
        Self {
            path: path.into(),
            access,
            source: Source::Named,
        }
    }

    pub fn prefix(path: impl Into<PathBuf>, access: Access) -> Self {
        Self {
            path: path.into(),
            access,
            source: Source::Prefix,
        }
    }

    pub fn hidden(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            access: Access::ReadOnly,
            source: Source::Nothing,
        }
    }

    pub fn from(&self) -> Option<&Path> {
        match &self.source {
            Source::Same => Some(&self.path),
            Source::Host(from) => Some(from),
            Source::Nothing | Source::Named | Source::Prefix => None,
        }
    }
}

pub fn skill_asset_mounts(data_dir: &Path, placing: Placing) -> Result<Vec<Mount>, Error> {
    let assets = x100_skills::materialize_assets(data_dir)
        .map_err(|e| Error::Spec(format!("materializing skill assets: {e}")))?;
    Ok(assets
        .into_iter()
        .map(|a| placing.mount(a.host, a.sandbox, Access::ReadOnly))
        .collect())
}

pub const ORCHESTRATION_AT: &str = "/x100/orchestration";
pub const ORCHESTRATION_ENV: &str = "X100_ORCHESTRATION";

pub fn orchestration_dir(project_dir: &Path, run: &str) -> PathBuf {
    project_dir.join("orchestration").join(run)
}

pub fn orchestration_mount(
    project_dir: &Path,
    run: &str,
    placing: Placing,
) -> Result<Mount, Error> {
    let host = orchestration_dir(project_dir, run);
    std::fs::create_dir_all(&host).map_err(io(format!("making {}", host.display())))?;
    Ok(placing.mount(host, ORCHESTRATION_AT, Access::ReadWrite))
}

pub fn orchestration_env(seen: &Path) -> Option<(String, String)> {
    (seen != Path::new(ORCHESTRATION_AT))
        .then(|| (ORCHESTRATION_ENV.to_owned(), seen.display().to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Spec(String),
    #[error("{what}: {source}")]
    Io {
        what: String,
        #[source]
        source: std::io::Error,
    },
    #[error("no process {0} in this sandbox")]
    NoProcess(ProcessId),
    #[error("process {id} ended but not all it started: {left}")]
    Left { id: ProcessId, left: String },
    #[error("still running after they were ended: {0}")]
    StillRunning(String),
}

pub(crate) fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |source| Error::Io { what, source }
}

pub(crate) trait Enter: Send + Sync {
    fn command(&self, line: CommandLine, id: Option<ProcessId>) -> CommandLine;
    fn finish(&self, _id: ProcessId) -> Result<(), Error> {
        Ok(())
    }
    fn end(&self) -> Result<(), Error> {
        Ok(())
    }
    fn let_go(&self, anchor: u32) {
        signal(anchor, Signal::SIGKILL);
    }
    fn browsers(&self) -> Option<&Path> {
        None
    }
    fn stop_grace(&self) -> Duration {
        processes::GRACE
    }
}

pub struct Sandbox {
    spec: SandboxSpec,
    home: PathBuf,
    enter: Arc<dyn Enter>,
    anchor: u32,
    alive: Arc<AtomicBool>,
    anchor_task: Option<JoinHandle<()>>,
    ways: Arc<dyn Ways>,
    endpoints: Vec<Mapping>,
    processes: Processes,
}

pub(crate) struct Layout {
    pub home: PathBuf,
    pub tmp: PathBuf,
}

impl Layout {
    pub(crate) fn make(spec: &SandboxSpec) -> Result<Layout, Error> {
        check(spec)?;
        let layout = Layout {
            home: spec.dir.join("home"),
            tmp: spec.dir.join("tmp"),
        };
        for d in [&layout.home, &layout.tmp, &spec.dir.join("processes")] {
            std::fs::create_dir_all(d).map_err(io(format!("making {}", d.display())))?;
        }
        Ok(layout)
    }
}

fn check(spec: &SandboxSpec) -> Result<(), Error> {
    let name_ok = !spec.name.is_empty()
        && spec
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !name_ok {
        return Err(Error::Spec(format!("bad sandbox name {:?}", spec.name)));
    }
    let named = spec.paths.iter().map(|m| &m.path);
    for p in std::iter::once(&spec.worktree)
        .chain(&spec.programs)
        .chain(named)
        .chain(std::iter::once(&spec.dir))
    {
        if !p.is_absolute() {
            return Err(Error::Spec(format!("{} is not absolute", p.display())));
        }
    }
    let shown = spec.paths.iter().filter_map(Mount::from);
    for p in std::iter::once(&spec.worktree)
        .map(PathBuf::as_path)
        .chain(spec.programs.iter().map(PathBuf::as_path))
        .chain(shown)
    {
        if !p.is_absolute() {
            return Err(Error::Spec(format!("{} is not absolute", p.display())));
        }
        if !p.exists() {
            return Err(Error::Spec(format!("{} does not exist", p.display())));
        }
    }
    for m in spec.paths.iter().filter(|m| m.source == Source::Nothing) {
        match m.path.symlink_metadata() {
            Ok(md) if !md.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(Error::Spec(format!(
                    "{} is a link and cannot be hidden",
                    m.path.display()
                )));
            }
            Err(_) => {
                return Err(Error::Spec(format!("{} does not exist", m.path.display())));
            }
        }
    }
    Ok(())
}

pub(crate) fn only_mounts(spec: &SandboxSpec) -> Result<(), Error> {
    match spec
        .paths
        .iter()
        .find(|m| matches!(m.source, Source::Named | Source::Prefix))
    {
        Some(m) => Err(Error::Spec(format!(
            "{} is allowed by name, which only Seatbelt can do",
            m.path.display()
        ))),
        None => Ok(()),
    }
}

pub(crate) fn mounts(spec: &SandboxSpec, layout: &Layout) -> Vec<Mount> {
    let mut all: Vec<Mount> = spec
        .programs
        .iter()
        .map(Mount::read_only)
        .chain(spec.paths.iter().cloned())
        .chain([
            Mount::read_write(&layout.home),
            Mount::read_write(&spec.worktree),
        ])
        .collect();
    all.sort_by_key(|m| m.path.components().count());
    all.extend(pins(&all));
    all.sort_by_key(|m| m.path.components().count());
    all
}

fn pins(all: &[Mount]) -> Vec<Mount> {
    let kept = all.iter().filter(|m| m.access == Access::ReadOnly);
    let above: BTreeSet<&Path> = kept.flat_map(|m| m.path.ancestors().skip(1)).collect();
    above.into_iter().filter_map(|f| pin(all, f)).collect()
}

fn pin(all: &[Mount], folder: &Path) -> Option<Mount> {
    let holder = all.iter().rfind(|m| folder.starts_with(&m.path))?;
    if holder.path == folder || holder.access == Access::ReadOnly {
        return None;
    }
    let inside = folder.strip_prefix(&holder.path).ok()?;
    let from = holder.from()?.join(inside);
    let is_folder = from.symlink_metadata().is_ok_and(|m| m.is_dir());
    is_folder.then(|| Mount::bound(from, folder, Access::ReadWrite))
}

pub(crate) fn sandbox_env() -> Vec<(String, String)> {
    vec![("TMPDIR".to_owned(), "/tmp".to_owned())]
}

impl Sandbox {
    pub(crate) async fn assemble(
        spec: SandboxSpec,
        layout: Layout,
        enter: Arc<dyn Enter>,
        mut anchor: Child,
        ways: Arc<dyn Ways>,
    ) -> Result<Sandbox, Error> {
        let pid = anchor.id().unwrap_or_default();
        let alive = Arc::new(AtomicBool::new(true));
        let anchor_task = tokio::spawn({
            let alive = Arc::clone(&alive);
            async move {
                let _ = anchor.wait().await;
                alive.store(false, Ordering::SeqCst);
            }
        });
        let mut sandbox = Sandbox {
            processes: Processes::new(spec.dir.join("processes"), Arc::clone(&enter)),
            home: layout.home,
            enter,
            anchor: pid,
            alive,
            anchor_task: Some(anchor_task),
            ways,
            endpoints: Vec::new(),
            spec,
        };
        let endpoints = if sandbox.spec.network {
            Vec::new()
        } else {
            sandbox.spec.endpoints.clone()
        };
        for to in endpoints {
            match sandbox.forward(to).await {
                Ok(mapped) => sandbox.endpoints.push(mapped),
                Err(e) => {
                    sandbox.destroy().await?;
                    return Err(e);
                }
            }
        }
        Ok(sandbox)
    }

    pub fn worktree(&self) -> &Path {
        &self.spec.worktree
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn browsers(&self) -> Option<&Path> {
        self.enter.browsers()
    }

    pub fn programs(&self) -> &[PathBuf] {
        &self.spec.programs
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn wrap(&self) -> CommandWrapper {
        let enter = Arc::clone(&self.enter);
        let alive = Arc::clone(&self.alive);
        CommandWrapper::new(move |line| wrapped(&*enter, &alive, line, None))
    }

    pub async fn forward(&self, to: SocketAddr) -> Result<Mapping, Error> {
        self.forwarder().forward(to).await
    }

    pub fn forwarder(&self) -> Forwarder {
        Forwarder(Arc::clone(&self.ways))
    }

    pub fn endpoint(&self, to: SocketAddr) -> Option<SocketAddr> {
        self.endpoints
            .iter()
            .find(|m| m.to == to)
            .map(Mapping::inside)
    }

    pub fn anchor(&self) -> u32 {
        self.anchor
    }

    pub fn dir(&self) -> &Path {
        &self.spec.dir
    }

    pub fn tmp(&self) -> PathBuf {
        self.spec.dir.join("tmp")
    }

    pub async fn start_process(
        &self,
        line: CommandLine,
        env: Vec<(String, String)>,
        expose: Option<u16>,
    ) -> Result<Started, Error> {
        let mut env = env;
        if !env.iter().any(|(k, _)| k == "HOME") {
            env.push(("HOME".into(), self.home.display().to_string()));
        }
        let exposure = match expose {
            Some(port) => Some(self.ways.expose(port).await?),
            None => None,
        };
        let port = exposure.as_ref().map(|(port, _, _)| *port);
        if let Some(port) = port {
            env.retain(|(k, _)| k != "PORT");
            env.push(("PORT".into(), port.to_string()));
        }
        let exposed = exposure.as_ref().map(|(_, addr, _)| *addr);
        let line_of = line.clone();
        let (id, exit) = self
            .processes
            .start(
                line,
                |id| wrapped(&*self.enter, &self.alive, line_of, Some(id)),
                &env,
                &self.spec.worktree,
                exposure.map(|(_, addr, held)| (addr, held)),
            )
            .await?;
        Ok(Started {
            id,
            port,
            exposed,
            exit,
        })
    }

    pub fn processes(&self) -> Vec<ProcessInfo> {
        self.processes.list()
    }

    pub async fn stop_process(&self, id: ProcessId) -> Result<(), Error> {
        self.processes.stop(id).await
    }

    pub async fn destroy(mut self) -> Result<(), Error> {
        let enter = Arc::clone(&self.enter);
        let ended = tokio::task::spawn_blocking(move || enter.end())
            .await
            .map_err(|e| Error::Spec(e.to_string()))?;
        if self.alive.load(Ordering::SeqCst) {
            signal(self.anchor, Signal::SIGKILL);
        }
        if let Some(task) = self.anchor_task.take() {
            let _ = task.await;
        }
        self.processes.stop_all().await;
        ended?;
        let dir = self.spec.dir.clone();
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&dir))
            .await
            .map_err(|e| Error::Spec(e.to_string()))?
            .or_else(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(e),
            })
            .map_err(io(format!("removing {}", self.spec.dir.display())))
    }
}

fn wrapped(
    enter: &dyn Enter,
    alive: &AtomicBool,
    line: CommandLine,
    id: Option<ProcessId>,
) -> CommandLine {
    if alive.load(Ordering::SeqCst) {
        return enter.command(line, id);
    }
    CommandLine {
        program: PathBuf::from("/nonexistent/x100-sandbox-is-gone"),
        args: Vec::new(),
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if self.alive.load(Ordering::SeqCst) {
            self.enter.let_go(self.anchor);
        }
        self.processes.kill_all();
    }
}

#[derive(Debug)]
pub struct Started {
    pub id: ProcessId,
    pub port: Option<u16>,
    pub exposed: Option<SocketAddr>,
    pub exit: Exit,
}

#[derive(Clone)]
pub struct Forwarder(Arc<dyn Ways>);

impl Forwarder {
    pub async fn forward(&self, to: SocketAddr) -> Result<Mapping, Error> {
        let inside = self.0.forward(to).await?;
        Ok(Mapping {
            ways: Arc::downgrade(&self.0),
            to,
            inside,
        })
    }
}

#[must_use = "the address stops being reachable inside when this is dropped"]
pub struct Mapping {
    ways: Weak<dyn Ways>,
    to: SocketAddr,
    inside: SocketAddr,
}

impl Mapping {
    pub fn inside(&self) -> SocketAddr {
        self.inside
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if let Some(ways) = self.ways.upgrade() {
            ways.unforward(self.inside);
        }
    }
}

pub(crate) fn signal(pid: u32, signal: Signal) {
    if let Ok(pid) = i32::try_from(pid) {
        let _ = kill(Pid::from_raw(pid), signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plain_folder_between_a_writable_one_and_a_kept_one_is_pinned() {
        let base = tempfile::tempdir().unwrap();
        let at = |p: &str| base.path().join(p);
        for folder in ["w/mid/low/kept", "w/a/b/c/kept", "w/free", "r/mid/kept"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        let all = [
            Mount::read_only(at("r")),
            Mount::read_write(at("w")),
            Mount::read_write(at("w/a/b")),
            Mount::read_only(at("r/mid/kept")),
            Mount::read_only(at("w/mid/low/kept")),
            Mount::read_only(at("w/a/b/c/kept")),
        ];
        let pinned: Vec<PathBuf> = pins(&all).into_iter().map(|m| m.path).collect();
        assert_eq!(pinned, ["w/a", "w/a/b/c", "w/mid", "w/mid/low"].map(at));
    }

    #[test]
    fn a_pin_under_a_bound_folder_comes_from_where_that_folder_does() {
        let base = tempfile::tempdir().unwrap();
        let host = base.path().join("host");
        std::fs::create_dir_all(host.join("mid/kept")).unwrap();
        let all = [
            Mount::bound(&host, "/inside", Access::ReadWrite),
            Mount::read_only("/inside/mid/kept"),
        ];
        let from = host.join("mid");
        assert_eq!(
            pins(&all),
            [Mount::bound(from, "/inside/mid", Access::ReadWrite)]
        );
    }
}
