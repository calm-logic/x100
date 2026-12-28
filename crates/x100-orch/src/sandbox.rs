use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use x100_core::harness::{HarnessKind, HarnessProvider};
use x100_core::id::{AgentId, HarnessId, ProjectId, TaskId};
use x100_core::process::{Exposed, ProcessName};
use x100_core::run::Lease;
use x100_core::settings::DaemonSettings;
use x100_harness::{CommandLine, CommandWrapper, Expose, LoginPlace, ToolEndpoint};
use x100_sandbox::toolchain::Node;
use x100_sandbox::{
    Access, Backend, Exit, Mapping, Mount, Placing, ProcessId, Sandbox, SandboxSpec, Toolchain,
};
use x100_store::short_id as short;
use x100_vault::{Proxy, Requester, Route};

use crate::processes::ProcessRegistry;

pub struct Containment {
    pub backend: Result<Arc<dyn Backend>, String>,
    pub dir: PathBuf,
    pub tag: String,
    pub programs: Vec<PathBuf>,
    pub toolchain: Toolchain,
    pub builds: Option<PathBuf>,
    pub proxy: Option<(Proxy, PathBuf)>,
    pub private: crate::access::Private,
    pub data_dir: PathBuf,
}

pub(crate) struct Placed {
    pub wrap: CommandWrapper,
    pub expose: Expose,
    pub state: PathBuf,
    pub tmp: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub contained: bool,
    pub login: Option<LoginPlace>,
    pub toolchain: Option<String>,
    pub ended: Vec<ProcessName>,
    tools_at: Option<(SocketAddr, SocketAddr)>,
    _way: Option<Way>,
    _exposed: Arc<Mutex<Vec<Mapping>>>,
}

impl Placed {
    pub fn tools(&self, tools: ToolEndpoint) -> ToolEndpoint {
        let Some((outer, inside)) = self.tools_at else {
            return tools;
        };
        let Some(rest) = tools.url.strip_prefix(&format!("http://{outer}")) else {
            return tools;
        };
        ToolEndpoint {
            url: format!("http://{inside}{rest}"),
            ..tools
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Login {
    pub harness: HarnessId,
    pub kind: HarnessKind,
    pub dir: PathBuf,
    pub files: &'static [&'static str],
}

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

    pub(crate) fn of_login(login: &Login) -> Self {
        Self::of(&login.dir, login.files)
    }
}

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

    pub fn replaced(&self) -> bool {
        LoginFiles::of_login(&self.login) != self.files
    }
}

fn login_view(
    placing: Placing,
    sandboxes: &Path,
    login: Option<&Login>,
    sandbox: &Path,
) -> std::io::Result<(Vec<Mount>, Option<LoginPlace>)> {
    let Some(login) = login.filter(|l| l.dir.is_dir() && !l.files.is_empty()) else {
        return Ok((Vec::new(), None));
    };
    if placing == Placing::InPlace && login.kind.provider() == Some(HarnessProvider::ClaudeCode) {
        return Ok((Vec::new(), None));
    }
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

pub(crate) fn toolchain_env(programs: &[PathBuf]) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(cargo) = x100_sandbox::toolchain::cargo_home(programs) {
        env.push(("CARGO_HOME".to_owned(), cargo.display().to_string()));
    }
    if let Some(rustup) = programs.iter().find(|p| p.ends_with(".rustup")) {
        env.push(("RUSTUP_HOME".to_owned(), rustup.display().to_string()));
    }
    env
}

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

fn lease_dir(lease: Lease) -> String {
    format!("{}-{}", short(lease.run), lease.generation)
}

fn connection_dir(home: &Path, lease: Lease) -> Result<PathBuf, String> {
    let d = real_dir(home, Path::new("d/x100-sessions"))
        .and_then(|_| real_dir(home, Path::new("d")))
        .map_err(|e| format!("making {}/d: {e}", home.display()))?;
    let at = d.join(lease_dir(lease));
    if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.file_type().is_dir()) {
        std::fs::remove_file(&at).map_err(|e| format!("removing {}: {e}", at.display()))?;
    }
    Ok(at)
}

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

const LOCK_STALE: std::time::Duration = std::time::Duration::from_secs(60);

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

pub(crate) struct Way {
    _route: Route,
    _inside: Option<Mapping>,
}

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
            let inside = mapped.inside();
            if let Some(held) = holder.upgrade() {
                held.lock().expect("mappings lock").push(mapped);
            }
            Ok(inside)
        }
    });
    (expose, held)
}

struct AgentBox {
    project: ProjectId,
    name: String,
    sandbox: Sandbox,
    shown: Vec<Mount>,
    login: Option<Login>,
    login_place: Option<LoginPlace>,
    orchestration: PathBuf,
    processes: Mutex<HashMap<ProcessName, (ProcessId, Option<Way>)>>,
}

struct PreviewBox {
    name: String,
    id: u64,
    lead: AgentId,
    kind: PreviewKind,
}

enum PreviewKind {
    Sandboxed(Box<Sandbox>),
    Uncontained(Option<tokio::sync::oneshot::Sender<()>>),
}

#[derive(Debug, Default)]
pub(crate) struct BuildPlaces {
    pub roots: Vec<PathBuf>,
    pub locks: Vec<PathBuf>,
}

type BoxKey = (AgentId, Option<TaskId>);

pub(crate) struct Sandboxes {
    containment: Containment,
    backend: RwLock<Result<Arc<dyn Backend>, String>>,
    programs: RwLock<Vec<PathBuf>>,
    toolchain: RwLock<Toolchain>,
    boxes: tokio::sync::Mutex<HashMap<BoxKey, Arc<AgentBox>>>,
    previews: tokio::sync::Mutex<HashMap<ProjectId, PreviewBox>>,
    next_preview: std::sync::atomic::AtomicU64,
    registry: Arc<ProcessRegistry>,
}

const NO_PROXY: &[&str] = &["localhost", "127.0.0.1", "::1"];

impl Sandboxes {
    pub fn placing(&self) -> Placing {
        self.backend().map_or(Placing::Bound, |b| b.placing())
    }

    pub fn new(containment: Containment, registry: Arc<ProcessRegistry>) -> Self {
        Self {
            programs: RwLock::new(containment.programs.clone()),
            toolchain: RwLock::new(containment.toolchain.clone()),
            backend: RwLock::new(containment.backend.clone()),
            containment,
            boxes: tokio::sync::Mutex::new(HashMap::new()),
            previews: tokio::sync::Mutex::new(HashMap::new()),
            next_preview: std::sync::atomic::AtomicU64::new(1),
            registry,
        }
    }

    pub fn backend(&self) -> Result<Arc<dyn Backend>, String> {
        self.backend.read().expect("backend lock").clone()
    }

    pub fn set_backend(&self, backend: Result<Arc<dyn Backend>, String>) {
        *self.backend.write().expect("backend lock") = backend;
    }

    fn build_env(&self, settings: &DaemonSettings, sandbox: &Sandbox) -> Vec<(String, String)> {
        let mut env = toolchain_env(sandbox.programs());
        env.push(("CARGO_INCREMENTAL".into(), "0".into()));
        let shared = self.toolchain_in(settings, sandbox);
        let mut path = shared.path_front();
        env.extend(shared.env());
        let shown = sandbox.programs();
        let slots = match (&self.containment.builds, self.slots(settings)) {
            (Some(builds), Some((dir, n))) if shown.contains(builds) => {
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

    fn toolchain_in(&self, settings: &DaemonSettings, sandbox: &Sandbox) -> Toolchain {
        let mut chain = self.toolchain_now(settings);
        let shown = |paths: Vec<PathBuf>| paths.iter().all(|p| sandbox.programs().contains(p));
        chain.node = chain.node.filter(|n| shown(n.paths()));
        chain.playwright = chain.playwright.filter(|p| shown(p.paths()));
        if let (Some(p), Some(own)) = (chain.playwright.as_mut(), sandbox.browsers()) {
            p.browsers = own.to_path_buf();
        }
        chain
    }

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

    fn programs_with(&self, settings: &DaemonSettings) -> Vec<PathBuf> {
        let mut programs = self.programs.read().expect("programs lock").clone();
        programs.extend(settings.sandbox_programs.iter().cloned());
        programs.extend(self.toolchain_now(settings).paths());
        programs.extend(self.containment.builds.iter().cloned());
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

    pub fn proxy(&self) -> Option<&Proxy> {
        self.containment.proxy.as_ref().map(|(proxy, _)| proxy)
    }

    pub(crate) fn set_programs(&self, programs: Vec<PathBuf>) {
        *self.programs.write().expect("programs lock") = programs;
    }

    pub fn set_toolchain(&self, toolchain: Toolchain) {
        *self.toolchain.write().expect("toolchain lock") = toolchain;
    }

    pub fn private(&self) -> &crate::access::Private {
        &self.containment.private
    }

    pub async fn current(&self, agent: AgentId, task: Option<TaskId>, wanted: &[Mount]) -> bool {
        self.boxes
            .lock()
            .await
            .get(&(agent, task))
            .is_none_or(|b| b.shown == wanted)
    }

    pub(crate) async fn destroy_stale(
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
        telemetry: &[(&str, &str, &str)],
    ) -> Result<Placed, String> {
        let (agent, lease) = (requester.agent, requester.lease);
        if settings.run_without_sandbox {
            eprintln!(
                "x100: connection {lease} runs without a sandbox, as the daemon's \
                 run_without_sandbox setting allows: it can do anything you can"
            );
            let state = self
                .containment
                .dir
                .join("uncontained")
                .join(lease_dir(lease));
            let (way, env) = self
                .route(requester, login_hosts, provider, telemetry, None)
                .await?;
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
                tools_at: None,
                _way: way,
                _exposed: Arc::default(),
            });
        }
        let backend = self.backend().map_err(|why| {
            format!(
                "no sandbox can be made on this machine ({why}), so no connection is started; the \
                 daemon setting run_without_sandbox runs connections uncontained, which is unsafe"
            )
        })?;
        let (agent_box, ended) = self
            .sandbox_for(
                &backend,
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
            .route(requester, login_hosts, provider, telemetry, Some(sandbox))
            .await?;
        env.extend(self.build_env(settings, sandbox));
        env.extend(x100_sandbox::orchestration_env(&agent_box.orchestration));
        let (expose, exposed) = expose(sandbox);
        Ok(Placed {
            wrap: sandbox.wrap(),
            expose,
            state: connection_dir(sandbox.home(), lease)?,
            tmp: Some(sandbox.tmp()),
            env,
            contained: true,
            login: agent_box.login_place.clone(),
            toolchain: self.toolchain_in(settings, sandbox).note(),
            ended,
            tools_at: tools.and_then(|t| sandbox.endpoint(t).map(|inside| (t, inside))),
            _way: way,
            _exposed: exposed,
        })
    }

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
        let suffix = slot_suffix(agent, task);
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
        let (login_paths, login_place) = login_view(
            backend.placing(),
            &self.containment.dir,
            login.as_ref(),
            &sandbox_dir,
        )
        .map_err(|e| format!("the agent's sandbox could not be made: {e}"))?;
        paths.extend(login_paths);
        if let Some((_, cert)) = &self.containment.proxy {
            paths.push(Mount::read_only(cert));
        }
        paths.extend(shown.iter().cloned());
        paths.extend(
            x100_sandbox::skill_asset_mounts(&self.containment.data_dir, backend.placing())
                .map_err(|e| format!("the agent's sandbox could not be made: {e}"))?,
        );
        let project_dir = x100_store::project_dir(&self.containment.data_dir, project);
        let orchestration =
            x100_sandbox::orchestration_mount(&project_dir, &suffix, backend.placing())
                .map_err(|e| format!("the agent's sandbox could not be made: {e}"))?;
        let orchestration_seen = orchestration.path.clone();
        paths.push(orchestration);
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
            orchestration: orchestration_seen,
        });
        boxes.insert(box_key, Arc::clone(&made));
        Ok((made, ended))
    }

    async fn route(
        &self,
        requester: Requester,
        login_hosts: &[String],
        provider: &[String],
        telemetry: &[(&str, &str, &str)],
        sandbox: Option<&Sandbox>,
    ) -> Result<(Option<Way>, Vec<(String, String)>), String> {
        let Some((proxy, cert)) = &self.containment.proxy else {
            return Ok((None, Vec::new()));
        };
        let hosts: Vec<&str> = login_hosts.iter().map(String::as_str).collect();
        let provider: Vec<&str> = provider.iter().map(String::as_str).collect();
        let route = proxy
            .open_route_dropping(requester, &hosts, &provider, telemetry)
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
        let at = inside.as_ref().map_or(route.addr(), Mapping::inside);
        let env = x100_vault::sandbox_env(&route.url_at(at), cert, NO_PROXY);
        Ok((
            Some(Way {
                _route: route,
                _inside: inside,
            }),
            env,
        ))
    }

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
                "you have no sandbox to run a process in: this daemon runs connections \
                        without one"
                    .into(),
            );
        };
        let sandbox = &agent_box.sandbox;
        let logs = real_dir(sandbox.home(), Path::new("processes"))
            .map_err(|e| format!("making {}/processes: {e}", sandbox.home().display()))?;
        let log = logs.join(format!("{}.log", name.0));
        let (way, mut env) = self.route(requester, &[], &[], &[], Some(sandbox)).await?;
        env.extend(
            ["PATH", "LANG"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_owned(), v))),
        );
        env.extend(self.build_env(settings, sandbox));
        let line = CommandLine {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("exec >>{} 2>&1; {command}", shell_quote(&log)).into(),
            ],
        };
        let started = sandbox
            .start_process(line.with_vars(&beside_a_port(vars, port)), env, port)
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
            exposed: started
                .port
                .zip(started.exposed)
                .map(|(port, address)| Exposed { port, address }),
            exit: started.exit,
        })
    }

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

    pub async fn stop_process(
        &self,
        agent: AgentId,
        task: Option<TaskId>,
        name: &ProcessName,
    ) -> Result<(), String> {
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
            return Ok(());
        };
        match b.sandbox.stop_process(id).await {
            Ok(()) | Err(x100_sandbox::Error::NoProcess(_)) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub(crate) async fn command_box(
        &self,
        settings: &DaemonSettings,
        id: &str,
        checkout: &Path,
        run_in: &Path,
        network: bool,
        shown: &[Mount],
    ) -> Result<CommandBox, String> {
        if settings.run_without_sandbox {
            eprintln!(
                "x100: the check or after-merge command runs without a sandbox, as the \
                 daemon's run_without_sandbox setting allows: it can do anything you can"
            );
            return Ok(CommandBox {
                wrap: CommandWrapper::identity(),
                home: checkout.with_extension("home"),
                build_env: Vec::new(),
                sandbox: None,
                name: String::new(),
                registry: Arc::clone(&self.registry),
            });
        }
        let backend = self.backend().map_err(|why| {
            format!("no sandbox can be made on this machine ({why}), so it does not run")
        })?;
        let name = format!("{}-{id}", self.containment.tag);
        let programs = self.programs_with(settings);
        let mut paths: Vec<Mount> = shown.to_vec();
        if run_in != checkout {
            paths.push(Mount::read_write(checkout));
        }
        if network && let Some(resolver) = resolver_outside_etc() {
            paths.push(Mount::read_only(resolver));
        }
        paths.extend(
            x100_sandbox::skill_asset_mounts(&self.containment.data_dir, backend.placing())
                .map_err(|e| format!("its sandbox could not be made: {e}"))?,
        );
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
        Ok(CommandBox {
            wrap: sandbox.wrap(),
            home: sandbox.home().to_path_buf(),
            build_env: self.build_env(settings, &sandbox),
            sandbox: Some(sandbox),
            name,
            registry: Arc::clone(&self.registry),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_project_preview(
        &self,
        settings: &DaemonSettings,
        project: ProjectId,
        lead: AgentId,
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
        let vars = beside_a_port(vars, Some(port));

        if settings.run_without_sandbox {
            env.extend(vars);
            let log_dir = self.containment.dir.join("preview");
            std::fs::create_dir_all(&log_dir)
                .map_err(|e| format!("making {}: {e}", log_dir.display()))?;
            let log = log_dir.join(format!("{}.log", short(project)));
            env.push(("PORT".into(), port.to_string()));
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
            let mut child = {
                let _starting = x100_core::starting::lasting();
                cmd.spawn()
                    .map_err(|e| format!("the preview could not start: {e}"))?
            };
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
                    lead,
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

        let backend = self.backend().map_err(|why| {
            format!(
                "no sandbox can be made on this machine ({why}), so the preview cannot start; \
                 run_without_sandbox runs uncontained"
            )
        })?;
        let name = format!("{}-preview-{}", self.containment.tag, short(project));
        let mut paths = Vec::new();
        paths.extend(x100_sandbox::repo_paths(code_dir));
        let agents = code_dir.join(".x100");
        if agents.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            paths.push(Mount::hidden(agents));
        }
        paths.extend(shown.iter().cloned());
        paths.extend(
            x100_sandbox::skill_asset_mounts(&self.containment.data_dir, backend.placing())
                .map_err(|e| format!("the preview's sandbox did not start: {e}"))?,
        );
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
        env.extend(self.build_env(settings, &sandbox));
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
        let started = match sandbox
            .start_process(line.with_vars(&vars), env, Some(port))
            .await
        {
            Ok(started) => started,
            Err(e) => {
                let _ = sandbox.destroy().await;
                let _ = self.registry.forget_named(&key(&name));
                return Err(format!("the preview could not start: {e}"));
            }
        };
        let (Some(port), Some(address)) = (started.port, started.exposed) else {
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
                lead,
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

    pub(crate) async fn stop_project_preview(&self, project: ProjectId) -> Option<AgentId> {
        let preview = self.previews.lock().await.remove(&project)?;
        let lead = preview.lead;
        self.destroy_preview(preview).await;
        Some(lead)
    }

    pub(crate) async fn preview_exited(&self, project: ProjectId, id: u64) -> bool {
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

    pub(crate) fn remove_builds(&self) {
        if let Some(builds) = &self.containment.builds
            && let Err(e) = std::fs::remove_dir_all(builds)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("x100: could not remove {}: {e}", builds.display());
        }
    }

    pub(crate) async fn build_places(&self, agent: AgentId) -> BuildPlaces {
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

    pub(crate) async fn destroy_slot(
        &self,
        project: ProjectId,
        agent: AgentId,
        task: Option<TaskId>,
    ) -> Vec<ProcessName> {
        let removed = self.boxes.lock().await.remove(&(agent, task));
        let ended = match removed {
            Some(b) => self.destroy(b).await,
            None => Vec::new(),
        };
        let project_dir = x100_store::project_dir(&self.containment.data_dir, project);
        let dir = x100_sandbox::orchestration_dir(&project_dir, &slot_suffix(agent, task));
        remove_orchestration_if_settled(&dir);
        ended
    }

    pub(crate) async fn destroy_project(
        &self,
        project: ProjectId,
    ) -> Vec<(AgentId, Vec<ProcessName>)> {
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
        if let Some(lead) = self.stop_project_preview(project).await {
            ended.push((lead, vec![ProcessName(crate::PREVIEW_PROCESS.to_owned())]));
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

pub(crate) struct StartedProcess {
    pub log: PathBuf,
    pub id: ProcessId,
    pub exposed: Option<Exposed>,
    pub exit: Exit,
}

pub(crate) struct StartedPreview {
    pub id: u64,
    pub log: PathBuf,
    pub exposed: Exposed,
    pub exit: tokio::sync::oneshot::Receiver<Option<i32>>,
}

fn beside_a_port(mut vars: Vec<(String, String)>, port: Option<u16>) -> Vec<(String, String)> {
    vars.retain(|(name, _)| port.is_none() || name != "PORT");
    vars
}

pub(crate) struct CommandBox {
    pub wrap: CommandWrapper,
    pub home: PathBuf,
    pub build_env: Vec<(String, String)>,
    sandbox: Option<Sandbox>,
    name: String,
    registry: Arc<ProcessRegistry>,
}

impl CommandBox {
    pub fn contained(&self) -> bool {
        self.sandbox.is_some()
    }

    pub async fn end(mut self) {
        if let Some(sandbox) = self.sandbox.take()
            && let Err(e) = sandbox.destroy().await
        {
            eprintln!(
                "x100: the sandbox of a check or after-merge command could not be removed: {e}"
            );
        }
    }
}

impl Drop for CommandBox {
    fn drop(&mut self) {
        if !self.name.is_empty() {
            let _ = self.registry.forget_named(&key(&self.name));
        }
    }
}

fn resolver_outside_etc() -> Option<PathBuf> {
    let real = std::fs::canonicalize("/etc/resolv.conf").ok()?;
    (!real.starts_with("/etc") && real.is_file()).then_some(real)
}

fn key(name: &str) -> String {
    format!("sandbox {name}")
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

#[cfg(all(test, target_os = "macos"))]
#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

#[cfg(test)]
mod login_tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use x100_core::harness::HarnessKind;
    use x100_core::id::HarnessId;
    use x100_core::time::{FakeClock, Timestamp};
    use x100_harness::Harness;
    use x100_harness::claude::{ClaudeTerminal, ClaudeTerminalConfig};
    use x100_harness::fake::FakeHarness;
    use x100_sandbox::{Access, Mount, Source};

    use super::{Login, Placing, login_view, short};

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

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
            kind: program.kind(),
            dir: claude.clone(),
            files: program.login_files(),
        };
        let (mounts, place) = login_view(Placing::Bound, &sandboxes, Some(&login), &home).unwrap();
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
        for m in &mounts {
            let from = match &m.source {
                Source::Same | Source::Named | Source::Prefix => m.path.clone(),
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
        let names: Vec<_> = std::fs::read_dir(&own)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [".credentials.json"]);
        assert_eq!(std::fs::read(own.join(".credentials.json")).unwrap(), b"");
    }

    #[test]
    fn a_login_renamed_over_is_replaced_and_one_written_in_place_is_not() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let login = Login {
            harness: HarnessId::from_u128(1),
            kind: HarnessKind::ClaudeCodeTerminal,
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
            "a new connection's is current"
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
            kind: fake.kind(),
            dir: claude,
            files: fake.login_files(),
        };
        for login in [None, Some(&on_a_login)] {
            let (mounts, place) = login_view(Placing::Bound, &sandboxes, login, &home).unwrap();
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
            kind: HarnessKind::ClaudeCodeTerminal,
            dir: claude,
            files: &[".credentials.json"],
        };
        login_view(
            Placing::Bound,
            &sandboxes,
            Some(&login),
            &sandboxes.join("a"),
        )
        .unwrap();
        let names: Vec<_> = std::fs::read_dir(&shared)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["login"]);
        assert_eq!(std::fs::read_dir(shared.join("login")).unwrap().count(), 0);
    }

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
            kind: HarnessKind::ClaudeCodeTerminal,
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
            let (mounts, place) =
                login_view(Placing::Bound, &sandboxes, Some(&login), &sandbox).unwrap();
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

    fn claude_login(dir: &Path) -> Login {
        Login {
            harness: HarnessId::from_u128(5),
            kind: HarnessKind::ClaudeCodeTerminal,
            dir: dir.to_path_buf(),
            files: ClaudeTerminal::new(ClaudeTerminalConfig::new(), clock()).login_files(),
        }
    }

    #[test]
    fn a_login_is_not_shown_where_paths_are_shown_in_place() {
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let sandboxes = base.path().join("sb");
        let home = sandboxes.join("agent");
        let login = claude_login(&claude);
        let (mounts, place) =
            login_view(Placing::InPlace, &sandboxes, Some(&login), &home).unwrap();
        assert_eq!(mounts, Vec::<Mount>::new());
        assert!(place.is_none());
        assert!(!sandboxes.exists(), "nothing was made for the login");
    }

    fn codex_login(dir: &Path) -> Login {
        Login {
            harness: HarnessId::from_u128(6),
            kind: HarnessKind::CodexTerminal,
            dir: dir.to_path_buf(),
            files: &["auth.json"],
        }
    }

    #[test]
    fn another_harness_login_is_still_bound_where_paths_are_shown_in_place() {
        let base = tempfile::tempdir().unwrap();
        let (_, codex) = logins(base.path());
        let login = codex_login(&codex);
        let in_place = base.path().join("in-place");
        let bound = base.path().join("bound");
        let (shown, place) = login_view(
            Placing::InPlace,
            &in_place,
            Some(&login),
            &in_place.join("agent"),
        )
        .unwrap();
        let (expected, _) =
            login_view(Placing::Bound, &bound, Some(&login), &bound.join("agent")).unwrap();
        assert!(place.is_some());
        assert_eq!(shown.len(), expected.len());
        assert!(
            shown
                .iter()
                .any(|m| m.source == Source::Host(codex.join("auth.json"))),
            "{shown:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_seatbelt_sandbox_beside_another_harness_login_is_refused_by_name() {
        use x100_sandbox::{Backend, SandboxSpec, Seatbelt};
        if super::available::skip_without_sandbox() {
            return;
        }
        let base = tempfile::tempdir().unwrap();
        let (_, codex) = logins(base.path());
        let work = base.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let sandboxes = base.path().join("sb");
        let home = sandboxes.join("agent");
        let backend = Seatbelt::new(sandbox_helper());
        let (paths, _) = login_view(
            backend.placing(),
            &sandboxes,
            Some(&codex_login(&codex)),
            &home,
        )
        .unwrap();
        let refused = backend
            .create(SandboxSpec {
                name: format!("codex-login-{}", std::process::id()),
                dir: home,
                worktree: work,
                programs: Vec::new(),
                paths,
                endpoints: Vec::new(),
                network: false,
            })
            .await
            .err()
            .expect("a login Seatbelt cannot show is refused");
        assert!(
            format!("{refused:?}").contains("would be shown from another place"),
            "{refused:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_seatbelt_sandbox_is_made_beside_a_login_file_and_cannot_read_it() {
        use x100_sandbox::{Backend, CommandLine, SandboxSpec, Seatbelt};
        if super::available::skip_without_sandbox() {
            return;
        }
        let base = tempfile::tempdir().unwrap();
        let (claude, _) = logins(base.path());
        let token = claude.join(".credentials.json");
        assert_eq!(std::fs::read_to_string(&token).unwrap(), "dummy token");
        let work = base.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let sandboxes = base.path().join("sb");
        let home = sandboxes.join("agent");
        let backend = Seatbelt::new(sandbox_helper());
        let login = claude_login(&claude);
        let (paths, place) =
            login_view(backend.placing(), &sandboxes, Some(&login), &home).unwrap();
        let sandbox = backend
            .create(SandboxSpec {
                name: format!("login-{}", std::process::id()),
                dir: home,
                worktree: work,
                programs: Vec::new(),
                paths,
                endpoints: Vec::new(),
                network: false,
            })
            .await
            .expect("the sandbox is made while a login file exists");
        let line = sandbox.wrap().apply(CommandLine {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("echo inside; cat {}", super::shell_quote(&token)).into(),
            ],
        });
        let out = tokio::process::Command::new(&line.program)
            .args(&line.args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", sandbox.home())
            .current_dir(sandbox.worktree())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        sandbox.destroy().await.unwrap();
        assert!(place.is_none());
        assert!(said.contains("inside"), "{said}");
        assert!(!out.status.success(), "{said}");
        assert!(!said.contains("dummy token"), "{said}");
        assert!(said.contains("No such file or directory"), "{said}");
    }

    #[cfg(target_os = "macos")]
    fn sandbox_helper() -> PathBuf {
        let beside = std::env::current_exe()
            .unwrap()
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("x100-sandbox");
        assert!(
            beside.is_file(),
            "this test needs the sandbox's helper program at {}: run `cargo build --workspace` first",
            beside.display()
        );
        beside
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

pub(crate) fn slot_suffix(agent: AgentId, task: Option<TaskId>) -> String {
    match task {
        Some(t) => format!("{}-{}", short(agent), short(t)),
        None => short(agent),
    }
}

pub(crate) fn remove_orchestration_if_settled(dir: &Path) -> bool {
    if !dir.exists() {
        return false;
    }
    match x100_orchestrate::has_outstanding(dir) {
        Ok(false) => match std::fs::remove_dir_all(dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => {
                eprintln!("x100: could not remove {}: {e}", dir.display());
                false
            }
        },
        Ok(true) => false,
        Err(e) => {
            eprintln!(
                "x100: keeping {} because its state could not be read: {e}",
                dir.display()
            );
            false
        }
    }
}

#[cfg(test)]
mod tools_tests {
    use std::net::SocketAddr;

    use x100_harness::{CommandWrapper, Expose, ToolEndpoint};

    use super::Placed;

    fn placed(tools_at: Option<(SocketAddr, SocketAddr)>) -> Placed {
        Placed {
            wrap: CommandWrapper::identity(),
            expose: Expose::nothing(),
            state: "/state".into(),
            tmp: None,
            env: Vec::new(),
            contained: tools_at.is_some(),
            login: None,
            toolchain: None,
            ended: Vec::new(),
            tools_at,
            _way: None,
            _exposed: Default::default(),
        }
    }

    fn endpoint(url: &str) -> ToolEndpoint {
        ToolEndpoint {
            url: url.into(),
            token: "t".into(),
        }
    }

    #[test]
    fn the_tools_are_named_at_the_address_that_works_where_the_agent_runs() {
        let outer: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        let inside: SocketAddr = "127.0.0.1:20001".parse().unwrap();
        let url = "http://127.0.0.1:4000/runs/r/1/mcp";
        assert_eq!(placed(None).tools(endpoint(url)).url, url);
        assert_eq!(placed(Some((outer, outer))).tools(endpoint(url)).url, url);
        assert_eq!(
            placed(Some((outer, inside))).tools(endpoint(url)).url,
            "http://127.0.0.1:20001/runs/r/1/mcp"
        );
        assert_eq!(
            placed(Some((outer, inside))).tools(endpoint(url)).token,
            "t"
        );
    }
}

#[cfg(test)]
mod orchestration_cleanup_tests {
    use super::remove_orchestration_if_settled;

    const SMALL: &str = "version: 1\nbase: main\nlimits:\n  max_concurrent: 2\n  classes: { light: 2 }\n  max_attempts: 1\n  max_repair_rounds: 0\nnodes:\n  - id: a\n    kind: work\n    goal: one\n    resources: [light]\n    est_min: 1\n    budget_min: 2\n    accept: { cmd: \"true\" }\n  - id: b\n    kind: integrate\n    goal: two\n    after: [a]\n    resources: [light]\n    est_min: 1\n    budget_min: 2\n    accept: { cmd: \"true\" }\n";

    #[test]
    fn orchestration_dir_is_removed_only_when_no_attempts_are_outstanding() {
        let base = tempfile::tempdir().unwrap();
        let dir = x100_sandbox::orchestration_dir(base.path(), "run-a");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(remove_orchestration_if_settled(&dir));
        assert!(!dir.exists());

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(x100_orchestrate::PLAN_FILE), SMALL).unwrap();
        let args = |words: &[&str]| -> Vec<String> {
            let mut full = vec!["--dir".to_owned(), dir.display().to_string()];
            full.extend(words.iter().map(|w| (*w).to_owned()));
            full
        };
        let claimed: serde_json::Value =
            serde_json::from_str(&x100_orchestrate::run(&args(&["claim"]), 0).unwrap()).unwrap();
        let attempt = claimed["claimed"][0]["attempt"].as_str().unwrap();

        assert!(!remove_orchestration_if_settled(&dir));
        assert!(dir.is_dir());

        x100_orchestrate::run(&args(&["mark", "a", attempt, "done"]), 60).unwrap();
        assert!(remove_orchestration_if_settled(&dir));
        assert!(!dir.exists());
    }
}

#[cfg(test)]
mod toolchain_tests {
    use std::path::PathBuf;

    use super::toolchain_env;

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
        let like = vec![PathBuf::from("/home/b/x.cargo/registry")];
        assert!(toolchain_env(&like).is_empty());
    }
}
