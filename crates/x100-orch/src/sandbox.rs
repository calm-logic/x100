//! Where drivers run. Each agent has one sandbox, made when its first driver starts and kept while
//! its drivers come and go, so a new driver finds the files and the processes the last one left.
//! A project's CEO before the project is set up has one over its scratch directory, replaced by
//! one over its worktree once the project has code. A driver reaches the outside only through a
//! route of its own on the vault's proxy, mapped into the sandbox for the driver's life.
//!
//! Where no sandbox can be made, no driver starts, unless the builder turned on the daemon's
//! `run_without_sandbox` setting: then drivers run as the builder, uncontained.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use x100_core::id::{AgentId, DriverId, HarnessId, ProjectId, TaskId};
use x100_core::process::{Exposed, ProcessName};
use x100_core::settings::DaemonSettings;
use x100_drivers::{CommandLine, CommandWrapper, Expose, LoginPlace};
use x100_sandbox::toolchain::Node;
use x100_sandbox::{
    Access, Backend, Exit, Mapping, Mount, ProcessId, Sandbox, SandboxSpec, Toolchain,
};
use x100_store::short_id as short;
use x100_vault::{Proxy, Requester, Route};

use crate::processes::ProcessRegistry;

/// How this daemon contains its drivers, as it starts.
pub struct Containment {
    /// What makes sandboxes here, or why none can be made on this machine.
    pub backend: Result<Arc<dyn Backend>, String>,
    /// Each sandbox's own directory goes under this one, removed with the sandbox. Kept short: a
    /// Codex driver's socket is under it, and a socket's path is at most about a hundred bytes.
    pub dir: PathBuf,
    /// Makes sandbox names unique among every daemon on the machine.
    pub tag: String,
    /// The programs drivers run and what they need, shown read-only in every sandbox. The
    /// daemon's `sandbox_programs` setting adds to these.
    pub programs: Vec<PathBuf>,
    /// The Node and the Playwright every sandbox is given for the project's own work, shown
    /// read-only, first on `PATH`, and named in each agent's start pack. Its Playwright is
    /// filled in when the daemon has it ready ([`Sandboxes::set_toolchain`]).
    pub toolchain: Toolchain,
    /// Where the daemon made the shim every sandbox runs for cargo (`bin/cargo`,
    /// `x100d::contain::build_shim`), and its own build slots when the settings name no folder
    /// for them. Shown read-only in every sandbox, its `bin` first on the `PATH` while builds
    /// are limited. `None` limits nothing.
    pub builds: Option<PathBuf>,
    /// The egress proxy and its authority's public certificate, which a sandbox trusts. `None`
    /// gives drivers no proxy, for in-process tests that have no vault.
    pub proxy: Option<(Proxy, PathBuf)>,
    /// What no grant of the builder's may show besides credentials: x100's own data.
    pub private: crate::access::Private,
}

/// Where one driver runs and how it gets out, held for the driver's life.
pub(crate) struct Placed {
    pub wrap: CommandWrapper,
    pub expose: Expose,
    /// The driver's own directory, inside the sandbox's home.
    pub state: PathBuf,
    /// The sandbox's `/tmp`, on the daemon's side.
    pub tmp: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub contained: bool,
    /// Where the driver finds the builder's login it runs on, if it runs on one.
    pub login: Option<LoginPlace>,
    /// What the sandbox has of the shared toolchain, in a line for the start pack.
    pub toolchain: Option<String>,
    /// Processes of an earlier sandbox of the agent's that went with it.
    pub ended: Vec<ProcessName>,
    /// Dropping it closes the driver's way out.
    _way: Option<Way>,
    /// What the driver's harness mapped into the sandbox through `expose`, unmapped with it.
    _exposed: Arc<Mutex<Vec<Mapping>>>,
}

/// The builder's login a driver runs on, as [`crate::spec::login`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Login {
    pub harness: HarnessId,
    /// The builder's login directory. x100 lists its entries and never opens one.
    pub dir: PathBuf,
    /// The files of it the harness's program needs. A sandbox shows nothing of a login for a
    /// harness that names none.
    pub files: &'static [&'static str],
}

/// Which files a login's paths name now: each file's device and inode, read with `stat`, never
/// by opening it. A sandbox binds each login file by what the path names when the driver starts,
/// and keeps it for the driver's life. The builder's own program refreshes the login by writing a
/// new file and renaming it over the old one, so a driver started before then still reads the old
/// file, whose refresh token the refresh spent, and is refused once its access token runs out.
/// Comparing these tells that driver apart from one refused on the login as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoginFiles(Vec<Option<(u64, u64)>>);

impl LoginFiles {
    pub fn of(dir: &Path, files: &[&str]) -> Self {
        use std::os::unix::fs::MetadataExt;
        LoginFiles(
            files
                .iter()
                .map(|f| {
                    std::fs::metadata(dir.join(f))
                        .ok()
                        .map(|m| (m.dev(), m.ino()))
                })
                .collect(),
        )
    }

    pub fn of_login(login: &Login) -> Self {
        Self::of(&login.dir, login.files)
    }
}

/// The builder's login a contained driver was shown, and its files as they were when it started.
#[derive(Debug, Clone)]
pub(crate) struct ShownLogin {
    login: Login,
    files: LoginFiles,
}

impl ShownLogin {
    pub fn now(login: Login) -> Self {
        let files = LoginFiles::of_login(&login);
        Self { login, files }
    }

    /// Whether a file the driver reads was replaced since it started, so a refusal it met was of
    /// the old file and not of the login. A refresh the driver made itself writes the file in
    /// place, which replaces nothing.
    pub fn replaced(&self) -> bool {
        LoginFiles::of_login(&self.login) != self.files
    }
}

/// What a sandbox whose own directory will be `sandbox` shows of `login`, and where its driver
/// finds it there. The login's files, each bound read-write, go in a directory of the sandbox's
/// own beside its home, `logins/<harness>`, out of the agent's reach but through that bind, and
/// nothing else of the login is shown. That directory is shown at `logins/<harness>/login` under
/// `sandboxes`, the daemon's sandboxes directory, the same path in every sandbox on that login,
/// and `logins/<harness>` is shown read-write there too, so the lock Claude Code makes beside its
/// directory on a token refresh (`login.lock`) is one lock for every agent on the login. It is the
/// one directory those agents share; whatever else is in it when a sandbox is made, the daemon
/// removes and says so. Nothing made or bound here is followed through a link: what an agent left
/// in a directory that outlived its sandbox is removed first. Only entries' names are read, never
/// a file of the login.
fn login_view(
    sandboxes: &Path,
    login: Option<&Login>,
    sandbox: &Path,
) -> std::io::Result<(Vec<Mount>, Option<LoginPlace>)> {
    let Some(login) = login.filter(|l| l.dir.is_dir() && !l.files.is_empty()) else {
        return Ok((Vec::new(), None));
    };
    let h = short(login.harness);
    let own = real_dir(sandbox, &Path::new("logins").join(&h))?;
    let shared = real_dir(sandboxes, &Path::new("logins").join(&h))?;
    sweep_shared(&shared);
    let inside = real_dir(&shared, Path::new("login"))?;
    let mut paths = vec![
        Mount::read_write(&shared),
        Mount::bound(&own, &inside, Access::ReadWrite),
    ];
    for file in login.files {
        let from = login.dir.join(file);
        if !from.is_file() {
            continue;
        }
        // The mount point, made here as the builder rather than by the backend, and a plain
        // empty file: anything else there is removed first.
        let point = own.join(file);
        match std::fs::symlink_metadata(&point) {
            Ok(m) if m.file_type().is_file() && m.len() == 0 => {}
            Ok(m) if m.file_type().is_dir() => std::fs::remove_dir_all(&point)?,
            Ok(_) => std::fs::remove_file(&point)?,
            Err(_) => {}
        }
        if std::fs::symlink_metadata(&point).is_err() {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&point)?;
        }
        paths.push(Mount::bound(from, inside.join(file), Access::ReadWrite));
    }
    Ok((paths, Some(LoginPlace { inside, here: own })))
}

/// What points cargo and rustup inside a sandbox at the builder's registry and toolchain it
/// shows: `CARGO_HOME` for a shown `.cargo/registry`, `RUSTUP_HOME` for a shown `.rustup`. A
/// sandbox's home is its own, and each driver's within it, so without these every new driver
/// fetched the registry and installed the toolchain again into a home of its own (ADD-29). Both
/// are shown read-only and filled only by the builder's own cargo and rustup, so nothing an
/// agent compiles from them was written by another agent. A project's own `CARGO_HOME` or
/// `RUSTUP_HOME`, given after these, wins.
pub(crate) fn toolchain_env(programs: &[PathBuf]) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(cargo) = programs
        .iter()
        .find(|p| p.ends_with(".cargo/registry"))
        .and_then(|p| p.parent())
    {
        env.push(("CARGO_HOME".to_owned(), cargo.display().to_string()));
    }
    if let Some(rustup) = programs.iter().find(|p| p.ends_with(".rustup")) {
        env.push(("RUSTUP_HOME".to_owned(), rustup.display().to_string()));
    }
    env
}

/// Makes `slot0` to `slot<n-1>` in `dir` where they are missing, leaving those there as they
/// are: one may be held, by a sandbox's build or a wrapper of the builder's.
pub fn ensure_slots(dir: &Path, n: u32) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for i in 0..n {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(format!("slot{i}")))?;
    }
    Ok(())
}

/// Where a driver's own directory goes in a sandbox's home, which the agent writes: `d`, and the
/// `x100-sessions` beside the drivers' directories, are made directories of their own first, so
/// what the daemon then makes there for the driver is not made through a link the agent left.
fn driver_dir(home: &Path, driver: DriverId) -> Result<PathBuf, String> {
    let d = real_dir(home, Path::new("d/x100-sessions"))
        .and_then(|_| real_dir(home, Path::new("d")))
        .map_err(|e| format!("making {}/d: {e}", home.display()))?;
    let at = d.join(short(driver));
    if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.file_type().is_dir()) {
        std::fs::remove_file(&at).map_err(|e| format!("removing {}: {e}", at.display()))?;
    }
    Ok(at)
}

/// Makes `rel` under `base` a directory, each part a directory of its own: a link or a file in
/// the way is removed first, so nothing made under it, or bound from it, lands elsewhere.
pub(crate) fn real_dir(base: &Path, rel: &Path) -> std::io::Result<PathBuf> {
    let mut at = base.to_path_buf();
    if std::fs::symlink_metadata(&at).is_err() {
        std::fs::create_dir_all(&at)?;
    }
    for part in rel.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_dir() => continue,
            Ok(_) => std::fs::remove_file(&at)?,
            Err(_) => {}
        }
        match std::fs::create_dir(&at) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    Ok(at)
}

/// How long Claude Code's refresh lock may stand before it counts as stale, as Claude Code
/// itself takes it (it renews a held lock every five seconds).
const LOCK_STALE: std::time::Duration = std::time::Duration::from_secs(60);

/// Removes from a login's shared directory everything but the mount point `login`, empty on
/// this side, and a refresh lock in use: an empty `login.lock` directory renewed within
/// [`LOCK_STALE`]. Anything else an agent left there for the next is gone, and noted.
fn sweep_shared(shared: &Path) {
    let Ok(entries) = std::fs::read_dir(shared) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name();
        let empty_dir = |p: &Path| {
            p.symlink_metadata().is_ok_and(|m| m.is_dir())
                && std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())
        };
        let fresh = path
            .symlink_metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < LOCK_STALE));
        let keep = match name.to_str() {
            Some("login") => empty_dir(&path),
            Some("login.lock") => empty_dir(&path) && fresh,
            _ => false,
        };
        if keep {
            continue;
        }
        let gone = if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        eprintln!(
            "x100: removed {} from a login's shared directory, where only the refresh lock \
             belongs{}",
            path.display(),
            gone.err()
                .map(|e| format!(" (it could not be removed: {e})"))
                .unwrap_or_default()
        );
        if name == "login" {
            let _ = std::fs::create_dir_all(&path);
        }
    }
}

/// A route on the proxy and, in a sandbox, its address inside. Dropping it closes both: the host
/// may give the route's port to the next route, which must then find it free inside.
pub(crate) struct Way {
    _route: Route,
    _inside: Option<Mapping>,
}

/// An `expose` for a driver in `sandbox`, and what it mapped, which the driver's [`Placed`]
/// holds. A mapping made after the driver has ended is dropped at once.
fn expose(sandbox: &Sandbox) -> (Expose, Arc<Mutex<Vec<Mapping>>>) {
    let forwarder = sandbox.forwarder();
    let held = Arc::new(Mutex::new(Vec::new()));
    let holder = Arc::downgrade(&held);
    let expose = Expose::new(move |addr| {
        let (forwarder, holder) = (forwarder.clone(), holder.clone());
        async move {
            let mapped = forwarder
                .forward(addr)
                .await
                .map_err(std::io::Error::other)?;
            if let Some(held) = holder.upgrade() {
                held.lock().expect("mappings lock").push(mapped);
            }
            Ok(())
        }
    });
    (expose, held)
}

struct AgentBox {
    project: ProjectId,
    /// Unique on the machine; the process list knows its anchor by it.
    name: String,
    sandbox: Sandbox,
    /// What it shows besides the worktree, as the project's setup and grants said when it was
    /// made.
    shown: Vec<Mount>,
    /// The login it shows what a driver needs of, and where a driver finds it there.
    login: Option<Login>,
    login_place: Option<LoginPlace>,
    /// Each process `start_process` started, and the route it reaches the outside by.
    processes: Mutex<HashMap<ProcessName, (ProcessId, Option<Way>)>>,
}

struct PreviewBox {
    name: String,
    id: u64,
    ceo: AgentId,
    kind: PreviewKind,
}

enum PreviewKind {
    Sandboxed(Box<Sandbox>),
    Uncontained(Option<tokio::sync::oneshot::Sender<()>>),
}

/// What an agent's sandboxes hold of its builds, on the host.
#[derive(Debug, Default)]
pub(crate) struct BuildPlaces {
    pub roots: Vec<PathBuf>,
    pub locks: Vec<PathBuf>,
}

/// Sandbox key: `(agent, Some(task))` for a lead's or a worker's driver on a task, so each task
/// runs in a sandbox over its own worktree and shows no other; `(agent, None)` for the chief and
/// for a driver on no task.
type BoxKey = (AgentId, Option<TaskId>);

pub(crate) struct Sandboxes {
    containment: Containment,
    /// Replaced when a rescan finds the programs again.
    programs: RwLock<Vec<PathBuf>>,
    /// Replaced when the daemon has its Playwright ready.
    toolchain: RwLock<Toolchain>,
    boxes: tokio::sync::Mutex<HashMap<BoxKey, Arc<AgentBox>>>,
    /// Project-level preview servers running on each project's main checkout.
    previews: tokio::sync::Mutex<HashMap<ProjectId, PreviewBox>>,
    next_preview: std::sync::atomic::AtomicU64,
    registry: Arc<ProcessRegistry>,
}

/// The addresses a sandbox's own programs and servers use, which must not go through the proxy.
const NO_PROXY: &[&str] = &["localhost", "127.0.0.1", "::1"];

impl Sandboxes {
    pub fn new(containment: Containment, registry: Arc<ProcessRegistry>) -> Self {
        Self {
            programs: RwLock::new(containment.programs.clone()),
            toolchain: RwLock::new(containment.toolchain.clone()),
            containment,
            boxes: tokio::sync::Mutex::new(HashMap::new()),
            previews: tokio::sync::Mutex::new(HashMap::new()),
            next_preview: std::sync::atomic::AtomicU64::new(1),
            registry,
        }
    }

    /// What a command in `sandbox` is given so its builds use what the sandbox shows: the
    /// builder's toolchain ([`toolchain_env`]), the shared Node and Playwright the sandbox shows
    /// ([`Self::toolchain_in`]) first on its `PATH`, and with the daemon's build slots shown a
    /// `cargo` before them that takes one, and no incremental data. Given before the project's
    /// own variables.
    fn build_env(&self, settings: &DaemonSettings, sandbox: &Sandbox) -> Vec<(String, String)> {
        let mut env = toolchain_env(sandbox.programs());
        // Incremental data only speeds a rebuild of the same crate, and across a team's worktrees
        // it filled the builder's disk (2026-11-30). A project's own variables, given after, may
        // turn it back on.
        env.push(("CARGO_INCREMENTAL".into(), "0".into()));
        let shared = self.toolchain_in(settings, sandbox);
        let mut path = shared.path_front();
        env.extend(shared.env());
        let shown = sandbox.programs();
        let slots = match (&self.containment.builds, self.slots(settings)) {
            (Some(builds), Some((dir, n))) if shown.contains(builds) => {
                // A sandbox made before the folder was set shows x100's own slots, and keeps
                // taking them.
                let dir = if shown.contains(&dir.join("slot0")) {
                    dir
                } else {
                    builds.clone()
                };
                path.insert(0, builds.join("bin"));
                Some((dir, n))
            }
            _ => None,
        };
        if !path.is_empty() {
            path.extend(
                std::env::var_os("PATH")
                    .iter()
                    .flat_map(std::env::split_paths),
            );
            if let Ok(path) = std::env::join_paths(path) {
                env.push(("PATH".to_owned(), path.to_string_lossy().into_owned()));
            }
        }
        let Some((dir, n)) = slots else {
            return env;
        };
        env.extend([
            ("X100_BUILD_SLOTS".to_owned(), dir.display().to_string()),
            ("X100_BUILD_SLOT_COUNT".to_owned(), n.to_string()),
            (
                "X100_BUILD_MEMORY_FLOOR".to_owned(),
                settings.build_memory_floor.0.to_string(),
            ),
            (
                "X100_BUILD_LOCK".to_owned(),
                sandbox
                    .home()
                    .join(crate::buildout::BUILDING)
                    .display()
                    .to_string(),
            ),
        ]);
        env
    }

    /// The shared toolchain as sandboxes made now are given it: the daemon's, with its Node
    /// replaced by a Node install the builder lists in the daemon's `sandbox_programs` (a folder
    /// holding `bin/node`), the first there is.
    fn toolchain_now(&self, settings: &DaemonSettings) -> Toolchain {
        let mut chain = self.toolchain.read().expect("toolchain lock").clone();
        if let Some(node) = settings
            .sandbox_programs
            .iter()
            .filter(|p| p.join("bin/node").is_file())
            .find_map(|p| Node::at(p))
        {
            chain.node = Some(node);
        }
        chain
    }

    /// What `sandbox` shows of the shared toolchain: a part made ready after the sandbox was made,
    /// or one the builder changed since, is left out, since its files are not there.
    fn toolchain_in(&self, settings: &DaemonSettings, sandbox: &Sandbox) -> Toolchain {
        let mut chain = self.toolchain_now(settings);
        let shown = |paths: Vec<PathBuf>| paths.iter().all(|p| sandbox.programs().contains(p));
        chain.node = chain.node.filter(|n| shown(n.paths()));
        chain.playwright = chain.playwright.filter(|p| shown(p.paths()));
        chain
    }

    /// The build slots' folder and how many there are, with `slot0` to `slot<n-1>` made where
    /// missing, there and in x100's own folder, which a sandbox made before the folder was set
    /// still takes. `None` while builds are not limited.
    fn slots(&self, settings: &DaemonSettings) -> Option<(PathBuf, u32)> {
        let builds = self.containment.builds.as_ref()?;
        let n = settings.build_slots;
        if n == 0 {
            return None;
        }
        let dir = settings
            .build_slots_dir
            .clone()
            .unwrap_or_else(|| builds.clone());
        for at in [builds, &dir] {
            if let Err(e) = ensure_slots(at, n) {
                eprintln!(
                    "x100: could not make the build slots in {}: {e}",
                    at.display()
                );
            }
        }
        Some((dir, n))
    }

    /// What a sandbox shows read-only so drivers run: the programs drivers run and the daemon's
    /// `sandbox_programs`, each only if it exists.
    fn programs_with(&self, settings: &DaemonSettings) -> Vec<PathBuf> {
        let mut programs = self.programs.read().expect("programs lock").clone();
        programs.extend(settings.sandbox_programs.iter().cloned());
        programs.extend(self.toolchain_now(settings).paths());
        programs.extend(self.containment.builds.iter().cloned());
        // Of a folder the builder names, the slot files alone, each read-only: nothing else the
        // builder keeps there is shown. x100's own folder is shown whole above.
        if let Some((dir, n)) = self.slots(settings)
            && self.containment.builds.as_ref() != Some(&dir)
        {
            programs.extend((0..n).map(|i| dir.join(format!("slot{i}"))));
        }
        programs.retain(|p| p.exists());
        programs.sort();
        programs.dedup();
        programs
    }

    /// The vault's proxy, the daemon's only way out, when there is a vault.
    pub fn proxy(&self) -> Option<&Proxy> {
        self.containment.proxy.as_ref().map(|(proxy, _)| proxy)
    }

    pub fn set_programs(&self, programs: Vec<PathBuf>) {
        *self.programs.write().expect("programs lock") = programs;
    }

    /// The shared toolchain sandboxes made from now on are given. One made before keeps what it
    /// shows, and is told only of that.
    pub fn set_toolchain(&self, toolchain: Toolchain) {
        *self.toolchain.write().expect("toolchain lock") = toolchain;
    }

    pub fn private(&self) -> &crate::access::Private {
        &self.containment.private
    }

    /// Whether the agent's sandbox, if it has one, shows what `wanted` says. A sandbox's mounts
    /// are fixed when it is made, on both backends, so one that does not is made again.
    pub async fn current(&self, agent: AgentId, task: Option<TaskId>, wanted: &[Mount]) -> bool {
        self.boxes
            .lock()
            .await
            .get(&(agent, task))
            .is_none_or(|b| b.shown == wanted)
    }

    /// Destroys every sandbox of `project` that does not show what `wanted` says, returning the
    /// processes that ended with each. Called once their agents' drivers have ended.
    pub async fn destroy_stale(
        &self,
        project: ProjectId,
        wanted: &[Mount],
    ) -> Vec<(AgentId, Vec<ProcessName>)> {
        let gone: Vec<(AgentId, Arc<AgentBox>)> = {
            let mut boxes = self.boxes.lock().await;
            let stale: Vec<BoxKey> = boxes
                .iter()
                .filter(|(_, b)| b.project == project && b.shown != wanted)
                .map(|(k, _)| *k)
                .collect();
            stale
                .into_iter()
                .filter_map(|k| boxes.remove(&k).map(|b| (k.0, b)))
                .collect()
        };
        let mut ended = Vec::new();
        for (agent, b) in gone {
            ended.push((agent, self.destroy(b).await));
        }
        ended
    }

    /// Places `driver` of `agent`, which works in `dir`, in the agent's sandbox, making one if
    /// it has none over `dir`. `login_hosts` are relayed untouched by its proxy route,
    /// `provider` are the hosts of its model provider, which the gate is not asked about,
    /// `login` is the builder's login the driver runs on, of which the sandbox shows what the
    /// harness needs and nothing else, and `shown` what the project's setup and grants show. A
    /// sandbox made for another login, or none, is made again: its processes end with it.
    #[allow(clippy::too_many_arguments)]
    pub async fn place(
        &self,
        settings: &DaemonSettings,
        requester: Requester,
        task: Option<TaskId>,
        dir: &Path,
        tools: Option<SocketAddr>,
        git: Option<x100_sandbox::GitPrivate>,
        login: Option<Login>,
        shown: &[Mount],
        login_hosts: &[String],
        provider: &[String],
    ) -> Result<Placed, String> {
        let (agent, driver) = (requester.agent, requester.driver);
        if settings.run_without_sandbox {
            eprintln!(
                "x100: driver {driver} runs without a sandbox, as the daemon's \
                 run_without_sandbox setting allows: it can do anything you can"
            );
            let state = self.containment.dir.join("uncontained").join(short(driver));
            let (way, env) = self.route(requester, login_hosts, provider, None).await?;
            return Ok(Placed {
                wrap: CommandWrapper::identity(),
                expose: Expose::nothing(),
                state,
                tmp: None,
                env,
                contained: false,
                login: login.map(|l| LoginPlace::same(l.dir)),
                toolchain: None,
                ended: Vec::new(),
                _way: way,
                _exposed: Arc::default(),
            });
        }
        let backend = self.containment.backend.as_ref().map_err(|why| {
            format!(
                "no sandbox can be made on this machine ({why}), so no driver is started; the \
                 daemon setting run_without_sandbox runs drivers uncontained, which is unsafe"
            )
        })?;
        let (agent_box, ended) = self
            .sandbox_for(
                backend,
                settings,
                requester.project,
                (agent, task),
                dir,
                tools,
                git,
                login,
                shown,
            )
            .await?;
        let sandbox = &agent_box.sandbox;
        let (way, mut env) = self
            .route(requester, login_hosts, provider, Some(sandbox))
            .await?;
        env.extend(self.build_env(settings, sandbox));
        let (expose, exposed) = expose(sandbox);
        Ok(Placed {
            wrap: sandbox.wrap(),
            expose,
            state: driver_dir(sandbox.home(), driver)?,
            tmp: Some(sandbox.tmp()),
            env,
            contained: true,
            login: agent_box.login_place.clone(),
            toolchain: self.toolchain_in(settings, sandbox).note(),
            ended,
            _way: way,
            _exposed: exposed,
        })
    }

    /// The agent's sandbox over `dir`: the one it has, or a new one, replacing one over another
    /// directory or one that died. Returns the processes that ended with a replaced one.
    #[allow(clippy::too_many_arguments)]
    async fn sandbox_for(
        &self,
        backend: &Arc<dyn Backend>,
        settings: &DaemonSettings,
        project: ProjectId,
        box_key: BoxKey,
        dir: &Path,
        tools: Option<SocketAddr>,
        git: Option<x100_sandbox::GitPrivate>,
        login: Option<Login>,
        shown: &[Mount],
    ) -> Result<(Arc<AgentBox>, Vec<ProcessName>), String> {
        let (agent, task) = box_key;
        let mut boxes = self.boxes.lock().await;
        // A sandbox made before the builder changed what the project shows, or granted or took
        // back a path, is made again.
        if let Some(b) = boxes.get(&box_key)
            && b.sandbox.worktree() == dir
            && b.shown == shown
            && b.login == login
            && b.sandbox.is_alive()
        {
            return Ok((Arc::clone(b), Vec::new()));
        }
        let ended = match boxes.remove(&box_key) {
            Some(old) => self.destroy(old).await,
            None => Vec::new(),
        };
        let suffix = match task {
            Some(t) => format!("{}-{}", short(agent), short(t)),
            None => short(agent),
        };
        let name = format!("{}-{suffix}", self.containment.tag);
        let sandbox_dir = self.containment.dir.join(&suffix);
        let mut paths = Vec::new();
        if dir.join(".git").is_file() {
            let git = git.ok_or_else(|| {
                format!(
                    "the agent's sandbox could not be made: {} has no private git store",
                    dir.display()
                )
            })?;
            paths.extend(
                x100_sandbox::git_paths(dir, &git, &sandbox_dir).map_err(|e| e.to_string())?,
            );
        }
        let (login_paths, login_place) =
            login_view(&self.containment.dir, login.as_ref(), &sandbox_dir)
                .map_err(|e| format!("the agent's sandbox could not be made: {e}"))?;
        paths.extend(login_paths);
        if let Some((_, cert)) = &self.containment.proxy {
            paths.push(Mount::read_only(cert));
        }
        paths.extend(shown.iter().cloned());
        let programs = self.programs_with(settings);
        let spec = SandboxSpec {
            dir: sandbox_dir,
            name: name.clone(),
            worktree: dir.to_path_buf(),
            programs,
            paths,
            endpoints: tools.into_iter().collect(),
            network: false,
        };
        let sandbox = backend
            .create(spec)
            .await
            .map_err(|e| format!("the agent's sandbox could not be made: {e}"))?;
        if let Err(e) = self.registry.record_named(&key(&name), sandbox.anchor()) {
            eprintln!("x100: could not write down sandbox {name}'s process: {e}");
        }
        let made = Arc::new(AgentBox {
            project,
            name,
            sandbox,
            processes: Mutex::new(HashMap::new()),
            shown: shown.to_vec(),
            login,
            login_place,
        });
        boxes.insert(box_key, Arc::clone(&made));
        Ok((made, ended))
    }

    /// A route on the proxy for `requester`, mapped into `sandbox` when there is one, and the
    /// environment that sends a program's traffic through it.
    async fn route(
        &self,
        requester: Requester,
        login_hosts: &[String],
        provider: &[String],
        sandbox: Option<&Sandbox>,
    ) -> Result<(Option<Way>, Vec<(String, String)>), String> {
        let Some((proxy, cert)) = &self.containment.proxy else {
            return Ok((None, Vec::new()));
        };
        let hosts: Vec<&str> = login_hosts.iter().map(String::as_str).collect();
        let provider: Vec<&str> = provider.iter().map(String::as_str).collect();
        let route = proxy
            .open_route(requester, &hosts, &provider)
            .await
            .map_err(|e| format!("could not open a route on the proxy: {e}"))?;
        let inside = match sandbox {
            Some(sandbox) => Some(
                sandbox
                    .forward(route.addr())
                    .await
                    .map_err(|e| e.to_string())?,
            ),
            None => None,
        };
        let env = x100_vault::sandbox_env(&route.url(), cert, NO_PROXY);
        Ok((
            Some(Way {
                _route: route,
                _inside: inside,
            }),
            env,
        ))
    }

    /// Starts `command` in the agent's sandbox, owned by the sandbox, its output appended to a
    /// file inside that the agent can read. With `port`, that port inside is opened on the
    /// host's loopback while the process runs.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_process(
        &self,
        requester: Requester,
        task: Option<TaskId>,
        name: &ProcessName,
        command: &str,
        port: Option<u16>,
        vars: Vec<(String, String)>,
        settings: &DaemonSettings,
    ) -> Result<StartedProcess, String> {
        let agent_box = {
            let boxes = self.boxes.lock().await;
            boxes
                .get(&(requester.agent, task))
                .or_else(|| boxes.get(&(requester.agent, None)))
                .cloned()
        };
        let Some(agent_box) = agent_box.filter(|b| b.sandbox.is_alive()) else {
            return Err(
                "you have no sandbox to run a process in: this daemon runs drivers \
                        without one"
                    .into(),
            );
        };
        let sandbox = &agent_box.sandbox;
        // In the agent's home, so a link it left there is removed rather than followed.
        let logs = real_dir(sandbox.home(), Path::new("processes"))
            .map_err(|e| format!("making {}/processes: {e}", sandbox.home().display()))?;
        let log = logs.join(format!("{}.log", name.0));
        let (way, mut env) = self.route(requester, &[], &[], Some(sandbox)).await?;
        env.extend(
            ["PATH", "LANG"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_owned(), v))),
        );
        env.extend(self.build_env(settings, sandbox));
        env.extend(vars);
        let line = CommandLine {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("exec >>{} 2>&1; {command}", shell_quote(&log)).into(),
            ],
        };
        let started = sandbox
            .start_process(line, env, port)
            .await
            .map_err(|e| format!("the process could not start: {e}"))?;
        agent_box
            .processes
            .lock()
            .expect("processes lock")
            .insert(name.clone(), (started.id, way));
        Ok(StartedProcess {
            log,
            id: started.id,
            exposed: port
                .zip(started.exposed)
                .map(|(port, address)| Exposed { port, address }),
            exit: started.exit,
        })
    }

    /// Crosses off a process that has exited, if it is still the one running under `name`: one
    /// stopped, or gone with its sandbox, was crossed off by what ended it. True if it was.
    pub async fn exited(
        &self,
        agent: AgentId,
        task: Option<TaskId>,
        name: &ProcessName,
        id: ProcessId,
    ) -> bool {
        let agent_box = {
            let boxes = self.boxes.lock().await;
            boxes
                .get(&(agent, task))
                .or_else(|| boxes.get(&(agent, None)))
                .cloned()
        };
        agent_box.is_some_and(|b| {
            let mut processes = b.processes.lock().expect("processes lock");
            let ours = processes
                .get(name)
                .is_some_and(|(running, _)| *running == id);
            if ours {
                processes.remove(name);
            }
            ours
        })
    }

    /// Stops a process `start_process` started, with everything it started.
    pub async fn stop_process(
        &self,
        agent: AgentId,
        task: Option<TaskId>,
        name: &ProcessName,
    ) -> Result<(), String> {
        // The sandbox of the driver's task first; a process started on another of the agent's
        // tasks runs in that task's sandbox.
        let agent_boxes: Vec<Arc<AgentBox>> = {
            let boxes = self.boxes.lock().await;
            let mut ours: Vec<(bool, Arc<AgentBox>)> = boxes
                .iter()
                .filter(|((a, _), _)| *a == agent)
                .map(|((_, t), b)| (*t != task, Arc::clone(b)))
                .collect();
            ours.sort_by_key(|(other, _)| *other);
            ours.into_iter().map(|(_, b)| b).collect()
        };
        let found = agent_boxes.iter().find_map(|b| {
            b.processes
                .lock()
                .expect("processes lock")
                .remove(name)
                .map(|(id, way)| (id, way, b))
        });
        let Some((id, _way, b)) = found else {
            // Its sandbox went with the daemon or with the project's setting up: nothing runs.
            return Ok(());
        };
        match b.sandbox.stop_process(id).await {
            Ok(()) | Err(x100_sandbox::Error::NoProcess(_)) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Places one lab run's driver in a fresh sandbox of its own over `dir`, the run's throwaway
    /// copy, made now and destroyed by [`Sandboxes::end_lab`]. Its route on the proxy is a lab
    /// driver's: no credential is given to it, and the gate lets it read but never write. Where
    /// no sandbox can be made it runs as work drivers do then: only if the builder turned on
    /// `run_without_sandbox`, uncontained.
    #[allow(clippy::too_many_arguments)]
    pub async fn place_lab(
        &self,
        settings: &DaemonSettings,
        requester: Requester,
        dir: &Path,
        tools: Option<SocketAddr>,
        login: Option<Login>,
        shown: &[Mount],
        login_hosts: &[String],
        provider: &[String],
    ) -> Result<LabBox, String> {
        let driver = requester.driver;
        if settings.run_without_sandbox {
            eprintln!(
                "x100: lab driver {driver} runs without a sandbox, as the daemon's \
                 run_without_sandbox setting allows"
            );
            let (way, env) = self.route(requester, login_hosts, provider, None).await?;
            return Ok(LabBox {
                placed: Placed {
                    wrap: CommandWrapper::identity(),
                    expose: Expose::nothing(),
                    state: dir.with_extension("state"),
                    tmp: None,
                    env,
                    contained: false,
                    login: login.map(|l| LoginPlace::same(l.dir)),
                    toolchain: None,
                    ended: Vec::new(),
                    _way: way,
                    _exposed: Arc::default(),
                },
                sandbox: None,
                name: String::new(),
            });
        }
        let backend = self.containment.backend.as_ref().map_err(|why| {
            format!("no sandbox can be made on this machine ({why}), so the lab cannot run")
        })?;
        let name = format!("{}-lab-{}", self.containment.tag, short(driver));
        let lab_dir = self.containment.dir.join(format!("lab-{}", short(driver)));
        let (mut paths, login_place) = login_view(&self.containment.dir, login.as_ref(), &lab_dir)
            .map_err(|e| format!("the lab's sandbox could not be made: {e}"))?;
        if let Some((_, cert)) = &self.containment.proxy {
            paths.push(Mount::read_only(cert));
        }
        paths.extend(shown.iter().cloned());
        let programs = self.programs_with(settings);
        let spec = SandboxSpec {
            dir: lab_dir,
            name: name.clone(),
            worktree: dir.to_path_buf(),
            programs,
            paths,
            endpoints: tools.into_iter().collect(),
            network: false,
        };
        let sandbox = backend
            .create(spec)
            .await
            .map_err(|e| format!("the lab's sandbox could not be made: {e}"))?;
        if let Err(e) = self.registry.record_named(&key(&name), sandbox.anchor()) {
            eprintln!("x100: could not write down sandbox {name}'s process: {e}");
        }
        let (way, mut env) = self
            .route(requester, login_hosts, provider, Some(&sandbox))
            .await?;
        env.extend(self.build_env(settings, &sandbox));
        let (expose, exposed) = expose(&sandbox);
        let placed = Placed {
            wrap: sandbox.wrap(),
            expose,
            state: driver_dir(sandbox.home(), driver)?,
            tmp: Some(sandbox.tmp()),
            env,
            contained: true,
            login: login_place,
            toolchain: self.toolchain_in(settings, &sandbox).note(),
            ended: Vec::new(),
            _way: way,
            _exposed: exposed,
        };
        Ok(LabBox {
            placed,
            sandbox: Some(sandbox),
            name,
        })
    }

    /// A sandbox of its own for one run of the objective's eval, made fresh: `run_in` (the
    /// directory the command starts in) inside `checkout` (the copy of main) read-write, the
    /// hidden files read-only, the programs agents have read-only, a home and a `/tmp` of its own,
    /// no credential and no proxy, and the machine's network only if `network`. It shows nothing
    /// an agent's sandbox shows read-write. With `run_without_sandbox` on it runs uncontained,
    /// as drivers then do; with no sandbox to be had otherwise, it does not run.
    #[allow(clippy::too_many_arguments)]
    pub async fn eval_box(
        &self,
        settings: &DaemonSettings,
        id: &str,
        checkout: &Path,
        run_in: &Path,
        hidden: Option<&Path>,
        network: bool,
        shown: &[Mount],
    ) -> Result<EvalBox, String> {
        if settings.run_without_sandbox {
            eprintln!(
                "x100: the objective's eval or the check command runs without a sandbox, as the \
                 daemon's run_without_sandbox setting allows: it can do anything you can"
            );
            return Ok(EvalBox {
                wrap: CommandWrapper::identity(),
                home: checkout.with_extension("home"),
                build_env: Vec::new(),
                sandbox: None,
                name: String::new(),
                registry: Arc::clone(&self.registry),
            });
        }
        let backend = self.containment.backend.as_ref().map_err(|why| {
            format!("no sandbox can be made on this machine ({why}), so it does not run")
        })?;
        let name = format!("{}-{id}", self.containment.tag);
        let programs = self.programs_with(settings);
        let mut paths: Vec<Mount> = hidden.into_iter().map(Mount::read_only).collect();
        paths.extend(shown.iter().cloned());
        if run_in != checkout {
            paths.push(Mount::read_write(checkout));
        }
        if network && let Some(resolver) = resolver_outside_etc() {
            paths.push(Mount::read_only(resolver));
        }
        let spec = SandboxSpec {
            dir: self.containment.dir.join(id),
            name: name.clone(),
            worktree: run_in.to_path_buf(),
            programs,
            paths,
            endpoints: Vec::new(),
            network,
        };
        let sandbox = backend
            .create(spec)
            .await
            .map_err(|e| format!("its sandbox could not be made: {e}"))?;
        if let Err(e) = self.registry.record_named(&key(&name), sandbox.anchor()) {
            eprintln!("x100: could not write down sandbox {name}'s process: {e}");
        }
        Ok(EvalBox {
            wrap: sandbox.wrap(),
            home: sandbox.home().to_path_buf(),
            build_env: self.build_env(settings, &sandbox),
            sandbox: Some(sandbox),
            name,
            registry: Arc::clone(&self.registry),
        })
    }

    /// Destroys a lab run's sandbox, with everything still running in it, and closes its route.
    pub async fn end_lab(&self, lab: LabBox) {
        let LabBox {
            placed,
            sandbox,
            name,
        } = lab;
        drop(placed);
        if let Some(sandbox) = sandbox {
            if let Err(e) = sandbox.destroy().await {
                eprintln!("x100: a lab sandbox could not be removed: {e}");
            }
            let _ = self.registry.forget_named(&key(&name));
        }
    }

    /// Starts a project-level preview server over `code_dir` (the project's main branch). Uses a
    /// dedicated sandbox when containment is enabled, or runs directly in `code_dir` when
    /// `run_without_sandbox` is set.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_project_preview(
        &self,
        settings: &DaemonSettings,
        project: ProjectId,
        ceo: AgentId,
        code_dir: &Path,
        command: &str,
        port: u16,
        shown: &[Mount],
        vars: Vec<(String, String)>,
    ) -> Result<StartedPreview, String> {
        let _ = self.stop_project_preview(project).await;
        let id = self
            .next_preview
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut env: Vec<(String, String)> = ["PATH", "LANG"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_owned(), v)))
            .collect();
        // Where the project's variables go: after the toolchain's, once the sandbox is made.
        let vars_at = env.len();
        env.extend(vars);

        if settings.run_without_sandbox {
            let log_dir = self.containment.dir.join("preview");
            std::fs::create_dir_all(&log_dir)
                .map_err(|e| format!("making {}: {e}", log_dir.display()))?;
            let log = log_dir.join(format!("{}.log", short(project)));
            let mut cmd = tokio::process::Command::new("/bin/sh");
            cmd.args([
                "-c",
                &format!("exec >>{} 2>&1; {command}", shell_quote(&log)),
            ])
            .current_dir(code_dir)
            .env_clear()
            .envs(env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("the preview could not start: {e}"))?;
            let pid = child.id();
            let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
            let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Option<i32>>();
            tokio::spawn(async move {
                let code = tokio::select! {
                    status = child.wait() => status.ok().and_then(|s| s.code()),
                    _ = stop_rx => {
                        if let Some(pid) = pid {
                            let pgid = nix::unistd::Pid::from_raw(-(pid as i32));
                            let _ = nix::sys::signal::kill(pgid, nix::sys::signal::Signal::SIGTERM);
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            let _ = nix::sys::signal::kill(pgid, nix::sys::signal::Signal::SIGKILL);
                        }
                        let _ = child.wait().await;
                        None
                    }
                };
                let _ = exit_tx.send(code);
            });
            let name = format!("{}-preview-{}", self.containment.tag, short(project));
            self.previews.lock().await.insert(
                project,
                PreviewBox {
                    name,
                    id,
                    ceo,
                    kind: PreviewKind::Uncontained(Some(stop_tx)),
                },
            );
            let exposed = Exposed {
                port,
                address: SocketAddr::from(([127, 0, 0, 1], port)),
            };
            return Ok(StartedPreview {
                id,
                log,
                exposed,
                exit: exit_rx,
            });
        }

        let backend = self.containment.backend.as_ref().map_err(|why| {
            format!(
                "no sandbox can be made on this machine ({why}), so the preview cannot start; \
                 run_without_sandbox runs uncontained"
            )
        })?;
        let name = format!("{}-preview-{}", self.containment.tag, short(project));
        let mut paths = Vec::new();
        paths.extend(x100_sandbox::repo_paths(code_dir));
        // The agents' worktrees and what their sandboxes write of the repository are no
        // preview's to see or change.
        let agents = code_dir.join(".x100");
        if agents.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            paths.push(Mount::hidden(agents));
        }
        paths.extend(shown.iter().cloned());
        let programs = self.programs_with(settings);
        let spec = SandboxSpec {
            dir: self.containment.dir.join(format!("p-{}", short(project))),
            name: name.clone(),
            worktree: code_dir.to_path_buf(),
            programs,
            paths,
            endpoints: Vec::new(),
            network: false,
        };
        let sandbox = backend
            .create(spec)
            .await
            .map_err(|e| format!("the preview's sandbox did not start: {e}"))?;
        if let Err(e) = self.registry.record_named(&key(&name), sandbox.anchor()) {
            eprintln!("x100: could not write down sandbox {name}'s process: {e}");
        }
        env.splice(vars_at..vars_at, self.build_env(settings, &sandbox));
        // In the agent's home, so a link it left there is removed rather than followed.
        let logs = real_dir(sandbox.home(), Path::new("processes"))
            .map_err(|e| format!("making {}/processes: {e}", sandbox.home().display()))?;
        let log = logs.join("preview.log");
        let line = CommandLine {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("exec >>{} 2>&1; {command}", shell_quote(&log)).into(),
            ],
        };
        let started = match sandbox.start_process(line, env, Some(port)).await {
            Ok(started) => started,
            Err(e) => {
                let _ = sandbox.destroy().await;
                let _ = self.registry.forget_named(&key(&name));
                return Err(format!("the preview could not start: {e}"));
            }
        };
        let Some(address) = started.exposed else {
            let _ = sandbox.destroy().await;
            let _ = self.registry.forget_named(&key(&name));
            return Err("the preview's port could not be exposed".into());
        };
        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Option<i32>>();
        tokio::spawn(async move {
            let code = started.exit.wait().await;
            let _ = exit_tx.send(code);
        });
        self.previews.lock().await.insert(
            project,
            PreviewBox {
                name,
                id,
                ceo,
                kind: PreviewKind::Sandboxed(Box::new(sandbox)),
            },
        );
        Ok(StartedPreview {
            id,
            log,
            exposed: Exposed { port, address },
            exit: exit_rx,
        })
    }

    /// Stops a project's daemon-managed preview server, if one is running. Returns the project's
    /// CEO id when one was stopped.
    pub async fn stop_project_preview(&self, project: ProjectId) -> Option<AgentId> {
        let preview = self.previews.lock().await.remove(&project)?;
        let ceo = preview.ceo;
        self.destroy_preview(preview).await;
        Some(ceo)
    }

    /// Crosses off a project preview that exited by itself. True if it was still the active one.
    pub async fn preview_exited(&self, project: ProjectId, id: u64) -> bool {
        let exited = {
            let mut previews = self.previews.lock().await;
            if previews.get(&project).is_some_and(|p| p.id == id) {
                previews.remove(&project)
            } else {
                None
            }
        };
        if let Some(preview) = exited {
            self.destroy_preview(preview).await;
            true
        } else {
            false
        }
    }

    async fn destroy_preview(&self, preview: PreviewBox) {
        let name = key(&preview.name);
        match preview.kind {
            PreviewKind::Sandboxed(sandbox) => {
                if let Err(e) = sandbox.destroy().await {
                    eprintln!("x100: a preview sandbox could not be removed: {e}");
                }
                let _ = self.registry.forget_named(&name);
            }
            PreviewKind::Uncontained(mut stop_tx) => {
                if let Some(tx) = stop_tx.take() {
                    let _ = tx.send(());
                }
            }
        }
    }

    /// Destroys every sandbox of `project`, returning the processes that ended with each agent's.
    /// Removes what the daemon made for builds, its shim and its own slots, once every sandbox
    /// that ran them is gone: like the sandboxes' own directories, it does not outlive the
    /// daemon. A folder the settings name for the slots is the builder's and stays.
    pub fn remove_builds(&self) {
        if let Some(builds) = &self.containment.builds
            && let Err(e) = std::fs::remove_dir_all(builds)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("x100: could not remove {}: {e}", builds.display());
        }
    }

    /// Where `agent`'s builds in its sandboxes leave output on the host: each sandbox's home and
    /// `/tmp`, and the lock file the cargo shim holds in each home while a build runs.
    pub async fn build_places(&self, agent: AgentId) -> BuildPlaces {
        let boxes = self.boxes.lock().await;
        let mut places = BuildPlaces::default();
        for (_, b) in boxes.iter().filter(|(k, _)| k.0 == agent) {
            places.roots.push(b.sandbox.home().to_owned());
            places.roots.push(b.sandbox.tmp());
            places
                .locks
                .push(b.sandbox.home().join(crate::buildout::BUILDING));
        }
        places.roots.sort();
        places.locks.sort();
        places
    }

    /// Destroys the sandbox of one slot, as when its task is done and its worktree goes,
    /// returning the processes that ended with it.
    pub async fn destroy_slot(&self, agent: AgentId, task: Option<TaskId>) -> Vec<ProcessName> {
        let removed = self.boxes.lock().await.remove(&(agent, task));
        match removed {
            Some(b) => self.destroy(b).await,
            None => Vec::new(),
        }
    }

    pub async fn destroy_project(&self, project: ProjectId) -> Vec<(AgentId, Vec<ProcessName>)> {
        let gone: Vec<(AgentId, Arc<AgentBox>)> = {
            let mut boxes = self.boxes.lock().await;
            let keys: Vec<BoxKey> = boxes
                .iter()
                .filter(|(_, b)| b.project == project)
                .map(|(k, _)| *k)
                .collect();
            keys.into_iter()
                .filter_map(|k| boxes.remove(&k).map(|b| (k.0, b)))
                .collect()
        };
        let mut ended = Vec::new();
        for (agent, b) in gone {
            ended.push((agent, self.destroy(b).await));
        }
        if let Some(ceo) = self.stop_project_preview(project).await {
            ended.push((ceo, vec![ProcessName(crate::PREVIEW_PROCESS.to_owned())]));
        }
        ended
    }

    async fn destroy(&self, b: Arc<AgentBox>) -> Vec<ProcessName> {
        let mut names: Vec<ProcessName> = b
            .processes
            .lock()
            .expect("processes lock")
            .drain()
            .map(|(n, _)| n)
            .collect();
        names.sort();
        let name = key(&b.name);
        // Every driver of the agent has ended, so nothing else holds the sandbox.
        match Arc::try_unwrap(b) {
            Ok(b) => {
                if let Err(e) = b.sandbox.destroy().await {
                    eprintln!("x100: a sandbox could not be removed: {e}");
                }
            }
            Err(b) => drop(b),
        }
        let _ = self.registry.forget_named(&name);
        names
    }
}

/// A process [`Sandboxes::start_process`] started.
pub(crate) struct StartedProcess {
    /// Where its output goes, inside the sandbox's home.
    pub log: PathBuf,
    pub id: ProcessId,
    pub exposed: Option<Exposed>,
    pub exit: Exit,
}

/// A project-level preview server [`Sandboxes::start_project_preview`] started.
pub(crate) struct StartedPreview {
    pub id: u64,
    pub log: PathBuf,
    pub exposed: Exposed,
    pub exit: tokio::sync::oneshot::Receiver<Option<i32>>,
}

/// One lab run's place: its driver's, and the sandbox made for it alone.
pub(crate) struct LabBox {
    pub placed: Placed,
    sandbox: Option<Sandbox>,
    name: String,
}

impl LabBox {
    /// `script` as a command run inside the run's sandbox, in its working directory.
    pub fn command(&self, script: &str) -> CommandLine {
        self.placed.wrap.apply(CommandLine {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
        })
    }
}

/// One run of the objective's eval: how its command is run, and the sandbox made for it alone,
/// which goes, with everything still running in it, when this does: at the run's end, at its
/// time limit, or when the daemon stops mid-run.
pub(crate) struct EvalBox {
    pub wrap: CommandWrapper,
    /// Its own home: inside the sandbox, or beside the copy of main when it runs uncontained.
    pub home: PathBuf,
    /// What its builds are given ([`Sandboxes::build_env`]), before the project's own variables.
    pub build_env: Vec<(String, String)>,
    sandbox: Option<Sandbox>,
    name: String,
    registry: Arc<ProcessRegistry>,
}

impl EvalBox {
    pub fn contained(&self) -> bool {
        self.sandbox.is_some()
    }

    /// Ends everything the run started and removes its sandbox.
    pub async fn end(mut self) {
        if let Some(sandbox) = self.sandbox.take()
            && let Err(e) = sandbox.destroy().await
        {
            eprintln!("x100: an eval's sandbox could not be removed: {e}");
        }
    }
}

impl Drop for EvalBox {
    fn drop(&mut self) {
        // A sandbox dropped undestroyed kills its anchor, and so everything inside, itself.
        if !self.name.is_empty() {
            let _ = self.registry.forget_named(&key(&self.name));
        }
    }
}

/// The file `/etc/resolv.conf` leads to when it is a link out of `/etc`, as under WSL
/// (`/mnt/wsl/resolv.conf`) or systemd-resolved (`/run/systemd/resolve/...`). A sandbox shows
/// `/etc` but not where such a link points, so an eval given the network could not resolve a name
/// without it. Only that one file is shown, read-only.
fn resolver_outside_etc() -> Option<PathBuf> {
    let real = std::fs::canonicalize("/etc/resolv.conf").ok()?;
    (!real.starts_with("/etc") && real.is_file()).then_some(real)
}

/// How the process list names a sandbox's anchor.
fn key(name: &str) -> String {
    format!("sandbox {name}")
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

#[cfg(test)]
mod login_tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use x100_core::id::HarnessId;
    use x100_core::time::{FakeClock, Timestamp};
    use x100_drivers::Harness;
    use x100_drivers::claude::{ClaudeTerminal, ClaudeTerminalConfig};
    use x100_drivers::fake::FakeHarness;
    use x100_sandbox::{Access, Mount, Source};

    use super::{Login, login_view, short};

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A dummy Claude Code login as the builder's would be, with their history beside the token,
    /// and a second harness's login.
    fn logins(base: &Path) -> (PathBuf, PathBuf) {
        let claude = base.join("claude-login");
        write(&claude.join(".credentials.json"), "dummy token");
        write(&claude.join("history.jsonl"), "builder history");
        write(
            &claude.join("projects/elsewhere/s.jsonl"),
            "builder session",
        );
        let codex = base.join("codex-login");
        write(&codex.join("auth.json"), "dummy codex token");
        write(&codex.join("history.jsonl"), "builder history");
        (claude, codex)
    }

    fn clock() -> Arc<FakeClock> {
        Arc::new(FakeClock::new(Timestamp::from_millis(0)))
    }

    #[test]
    fn a_terminal_harness_is_shown_its_token_file_and_its_own_directory_and_nothing_else() {
        let base = tempfile::tempdir().unwrap();
        let (claude, codex) = logins(base.path());
        let sandboxes = base.path().join("sb");
        let home = sandboxes.join("agent");
        let harness = HarnessId::from_u128(1);
        let program = ClaudeTerminal::new(ClaudeTerminalConfig::new(), clock());
        let login = Login {
            harness,
            dir: claude.clone(),
            files: program.login_files(),
        };
        let (mounts, place) = login_view(&sandboxes, Some(&login), &home).unwrap();
        let shared = sandboxes.join("logins").join(short(harness));
        let own = home.join("logins").join(short(harness));
        let inside = shared.join("login");
        assert_eq!(
            mounts,
            vec![
                Mount::read_write(&shared),
                Mount::bound(&own, &inside, Access::ReadWrite),
                Mount::bound(
                    claude.join(".credentials.json"),
                    inside.join(".credentials.json"),
                    Access::ReadWrite
                ),
            ]
        );
        // Nothing of either login is shown but the token file, wherever it would appear.
        for m in &mounts {
            let from = match &m.source {
                Source::Same => m.path.clone(),
                Source::Host(from) => from.clone(),
                Source::Nothing => continue,
            };
            assert!(!from.starts_with(&codex), "another harness's login: {m:?}");
            if from.starts_with(&claude) {
                assert_eq!(from, claude.join(".credentials.json"), "{m:?}");
            }
        }
        let place = place.expect("a place for the login");
        assert_eq!((place.inside, place.here), (inside, own.clone()));
        // The agent's own directory holds only the mount point of the token file, empty here:
        // the builder's token is never copied.
        let names: Vec<_> = std::fs::read_dir(&own)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [".credentials.json"]);
        assert_eq!(std::fs::read(own.join(".credentials.json")).unwrap(), b"");
    }

    /// The builder's program refreshing by renaming a new file over the old one leaves a driver
    /// started before on the old file; a driver's own refresh, written in place, does not.
    #[test]
    fn a_login_renamed_over_is_replaced_and_one_written_in_place_is_not() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let login = Login {
            harness: HarnessId::from_u128(1),
            dir: claude.clone(),
            files: &[".credentials.json"],
        };
        let shown = super::ShownLogin::now(login.clone());
        assert!(!shown.replaced());
        std::fs::write(claude.join(".credentials.json"), "refreshed in place").unwrap();
        assert!(!shown.replaced(), "written in place");
        write(&claude.join("new"), "refreshed elsewhere");
        std::fs::rename(claude.join("new"), claude.join(".credentials.json")).unwrap();
        assert!(shown.replaced(), "renamed over");
        assert!(
            !super::ShownLogin::now(login).replaced(),
            "a new driver's is current"
        );
    }

    #[test]
    fn a_harness_on_no_login_is_shown_nothing_of_any_login() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let script = base.path().join("fake.toml");
        write(
            &script,
            "[harness]\nname = \"fake\"\n\n[[model]]\nmodel = \"fake-small\"\n\
             context_window = 1000\nefforts = [\"low\"]\nprice = { input = 1.0, output = 1.0 }\n",
        );
        let fake = FakeHarness::new("/nonexistent/fake", &script, clock(), None).unwrap();
        let home = base.path().join("sb/agent");
        let sandboxes = base.path().join("sb");
        let on_a_login = Login {
            harness: HarnessId::from_u128(2),
            dir: claude,
            files: fake.login_files(),
        };
        for login in [None, Some(&on_a_login)] {
            let (mounts, place) = login_view(&sandboxes, login, &home).unwrap();
            assert!(mounts.is_empty(), "{mounts:?}");
            assert!(place.is_none());
        }
    }

    #[test]
    fn what_an_agent_leaves_in_a_logins_shared_directory_is_removed() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let sandboxes = base.path().join("sb");
        let harness = HarnessId::from_u128(3);
        let shared = sandboxes.join("logins").join(short(harness));
        write(&shared.join("note-for-the-next-agent"), "hello");
        write(&shared.join("login.lock/inside"), "x");
        write(&shared.join("login/stray"), "x");
        let login = Login {
            harness,
            dir: claude,
            files: &[".credentials.json"],
        };
        login_view(&sandboxes, Some(&login), &sandboxes.join("a")).unwrap();
        let names: Vec<_> = std::fs::read_dir(&shared)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["login"]);
        assert_eq!(std::fs::read_dir(shared.join("login")).unwrap().count(), 0);
    }

    /// A link an agent left where the daemon makes the login's place, as one in a sandbox
    /// directory that outlived its sandbox would be, is removed and not followed: nothing is made
    /// or bound under the place it names, and the sandbox still gets its token file.
    #[test]
    fn links_left_where_the_login_goes_are_not_followed() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let builders = base.path().join("builders-home");
        std::fs::create_dir_all(builders.join("inner")).unwrap();
        let sandboxes = base.path().join("sb");
        let harness = HarnessId::from_u128(4);
        let h = short(harness);
        let login = Login {
            harness,
            dir: claude.clone(),
            files: &[".credentials.json"],
        };
        let plants: [(&str, PathBuf); 3] = [
            ("logins", builders.clone()),
            ("logins/<h>", builders.join("inner")),
            ("logins/<h>/.credentials.json", builders.join("inner/x")),
        ];
        for (at, to) in plants {
            let sandbox = sandboxes.join(format!("agent-{}", at.len()));
            let at = sandbox.join(at.replace("<h>", &h));
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&to, &at).unwrap();
            let (mounts, place) = login_view(&sandboxes, Some(&login), &sandbox).unwrap();
            let own = sandbox.join("logins").join(&h);
            assert!(
                std::fs::symlink_metadata(&own)
                    .unwrap()
                    .file_type()
                    .is_dir(),
                "the login's place is a directory of the sandbox's own"
            );
            assert_eq!(place.unwrap().here, own);
            for m in &mounts {
                let from = match &m.source {
                    Source::Host(from) => from.clone(),
                    _ => m.path.clone(),
                };
                assert!(!from.starts_with(&builders), "{m:?}");
            }
            assert!(
                mounts
                    .iter()
                    .any(|m| m.source == Source::Host(claude.join(".credentials.json")))
            );
            let point = own.join(".credentials.json");
            assert!(
                std::fs::symlink_metadata(&point)
                    .unwrap()
                    .file_type()
                    .is_file()
            );
        }
        let mut made: Vec<_> = walk(&builders);
        made.sort();
        assert_eq!(
            made,
            [builders.join("inner")],
            "nothing was made in the builder's home"
        );
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if std::fs::symlink_metadata(&p).unwrap().is_dir() {
                found.extend(walk(&p));
            }
            found.push(p);
        }
        found
    }
}

#[cfg(test)]
mod toolchain_tests {
    use std::path::PathBuf;

    use super::toolchain_env;

    /// Cargo and rustup are pointed at what the sandbox shows of the builder's, and at nothing
    /// it does not show.
    #[test]
    fn cargo_and_rustup_are_pointed_at_the_builders_toolchain_only_when_it_is_shown() {
        let shown: Vec<PathBuf> = [
            "/home/b/.cargo/bin",
            "/home/b/.cargo/git",
            "/home/b/.cargo/registry",
            "/home/b/.local/bin/claude",
            "/home/b/.rustup",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(
            toolchain_env(&shown),
            vec![
                ("CARGO_HOME".to_owned(), "/home/b/.cargo".to_owned()),
                ("RUSTUP_HOME".to_owned(), "/home/b/.rustup".to_owned()),
            ]
        );
        let other: Vec<PathBuf> = ["/home/b/.cargo/bin", "/home/b/.local/bin/claude"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert!(toolchain_env(&other).is_empty());
        // A name that only ends the same way is not the registry.
        let like = vec![PathBuf::from("/home/b/x.cargo/registry")];
        assert!(toolchain_env(&like).is_empty());
    }
}
