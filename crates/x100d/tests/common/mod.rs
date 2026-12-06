//! A daemon as a child process on a socket in a temporary directory, and the client library as the
//! way in.
#![allow(dead_code)]

pub mod binary;
pub mod real;

// One rule for every package that starts a daemon: see the file.
#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;

// Stand-in programs are written so that running one cannot fail as "Text file busy": see the file.
#[path = "../../../x100-sandbox/tests/common/program.rs"]
pub mod program;

// What a project is in when a test times out: shared with the app's tests.
mod dump;
// Waiting on what a project does, not on a fixed time: shared with the app's tests.
mod until;
// Not every test binary uses each.
#[allow(unused_imports)]
pub use until::{HUNG, until, until_while, working};
// Not every test binary prints one.
#[allow(unused_imports)]
pub use dump::dump;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use x100_client::{Client, Options};
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::{DriverId, ProjectId};
use x100_proto::{CreateProject, Snapshot};

pub const WAIT: Duration = Duration::from_secs(30);

/// How long a daemon may take to open its socket. A daemon on real harnesses asks each installed
/// program for its models first, which took 12 to 18 s alone on this machine and more under load,
/// and one with sandboxes prepares them: more than `WAIT`.
pub const STARTUP: Duration = Duration::from_secs(120);

/// The client's copy of `project` once it holds everything the daemon had written when asked. A
/// request's answer, or a file an agent wrote, can arrive before the events that record what was
/// done: the protocol orders a connection's answers and its notifications in no way.
pub async fn caught_up(client: &Client, project: ProjectId) -> ProjectState {
    let written = client
        .request(x100_proto::GetProject { project })
        .await
        .expect("the project")
        .seq();
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (p.seq() >= written).then(|| p.clone())
        })
        .await
        .expect("the client catches up with the daemon")
}

/// A port for an agent's server inside its sandbox. It is below the ports Linux and macOS hand
/// out for listeners of their own by default: each driver's route is mapped inside at the port the
/// host gave it, and a server already there would refuse that driver its way out. It is claimed by
/// a lock on a file named for it, which no other test process on the machine takes while this one
/// holds it, and bound until [`Port::free`], so no other program has it either. The daemon needs the
/// port free to map it, so a test frees the bind when the daemon is about to start and keeps the
/// claim to the end.
pub fn server_port() -> (Port, u16) {
    const FROM: u16 = 10_000;
    const SPAN: u16 = 20_000;
    let dir = std::env::temp_dir().join("x100-test-ports");
    std::fs::create_dir_all(&dir).expect("the directory of port claims");
    let start = (std::process::id() % u32::from(SPAN)) as u16;
    (0..SPAN)
        .map(|i| FROM + (start + i) % SPAN)
        .find_map(|port| {
            let claim = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(port.to_string()))
                .ok()?;
            claim.try_lock().ok()?;
            let listener = std::net::TcpListener::bind(("127.0.0.1", port)).ok()?;
            Some((
                Port {
                    listener: Some(listener),
                    _claim: claim,
                },
                port,
            ))
        })
        .expect("a free port below the host's own")
}

/// A port claimed by [`server_port`], until dropped.
pub struct Port {
    listener: Option<std::net::TcpListener>,
    _claim: std::fs::File,
}

impl Port {
    /// Lets the daemon map the port while the test still holds the claim.
    pub fn free(&mut self) {
        self.listener = None;
    }
}

pub const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
# The CEO's task from the builder needs High, and a driver must meet it.
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1 }

# A turn that is still going when a test kills or stops the daemon.
[[turn]]
when = { input_contains = "SLEEP" }
repeat = true
# The background process stands for whatever a harness started and left running: it stays in the
# driver's process group when the driver itself is gone.
steps = [
  { run = "sleep 300 >/dev/null 2>&1 &" },
  { text = "going to sleep" },
  { sleep_ms = 120000 },
]

[[turn]]
when = { input_contains = "CRASH" }
repeat = true
steps = [{ text = "about to crash" }, { crash = 3 }]

[[turn]]
when = { input_contains = "TOOL" }
repeat = true
steps = [
  { call = { set_preview = { url = "http://localhost:1" } } },
  { text = "tried a tool" },
]

[[turn]]
when = { input_contains = "SLOW" }
repeat = true
steps = [
  { text = "thinking" },
  { sleep_ms = 700 },
  { call = { message = { to = "builder", body = "done thinking", attachments = [] } } },
]

# The CEO answers with `message`, as a model must: the text it writes is not a reply.
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { text = "reading the message" },
  { call = { message = { to = "builder", body = "heard: {{input}}", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { write = "notes/seen.md", content = "seen" },
  { usage = { input = 100, output = 20, cost_micros = 1234 } },
  { context = 5000 },
]

# Anything else, such as a job waking it, is told to the builder too, as a reply to nothing.
[[turn]]
repeat = true
steps = [
  { text = "reading the input" },
  { call = { message = { to = "builder", body = "heard: {{input}}", attachments = [] } } },
  { write = "notes/seen.md", content = "seen" },
  { usage = { input = 100, output = 20, cost_micros = 1234 } },
  { context = 5000 },
]
"#;

/// Set by `scripts/save-stored-log` to keep each test's databases when its [`Env`] is dropped.
const KEEP_STORES: &str = "X100_KEEP_STORES";

pub struct Env {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub scripts: PathBuf,
}

impl Env {
    pub fn new() -> Env {
        // Under the build's own directory, not `/tmp`, which a sandbox replaces with its own.
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a temporary directory");
        let data = dir.path().join("data");
        let scripts = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(scripts.join("fake.toml"), SCRIPT).unwrap();
        Env { dir, data, scripts }
    }

    pub fn socket(&self) -> PathBuf {
        self.data.join("x100d.sock")
    }

    /// Copies what the daemon stored to `$X100_KEEP_STORES/<test>`, for `scripts/save-stored-log`
    /// to make a replay fixture of. The databases only: code directories and files are not part of
    /// a stored log, and `env_dir` says which paths in it belong to this test's temporary folder.
    fn keep_stores(&self) {
        let Some(to) = std::env::var_os(KEEP_STORES) else {
            return;
        };
        if !self.data.join("daemon.sqlite").is_file() {
            return;
        }
        let test = std::thread::current()
            .name()
            .unwrap_or("main")
            .replace("::", "-");
        let to = Path::new(&to).join(test);
        let mut dbs = vec![(self.data.clone(), to.clone())];
        if let Ok(projects) = std::fs::read_dir(self.data.join("projects")) {
            dbs.extend(projects.flatten().map(|p| {
                let rel = Path::new("projects").join(p.file_name());
                (p.path(), to.join(rel))
            }));
        }
        for (from, to) in dbs {
            for f in std::fs::read_dir(&from).into_iter().flatten().flatten() {
                if f.file_name().to_string_lossy().contains(".sqlite") {
                    std::fs::create_dir_all(&to).unwrap();
                    std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
                }
            }
        }
        let roots = serde_json::json!({ "env_dir": self.dir.path() });
        std::fs::write(to.join("kept.json"), roots.to_string()).unwrap();
    }

    pub fn project_dir(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }

    /// Where the daemon makes a project's code directory when it is set up.
    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    pub fn daemon_args(&self, fake_harness: &Path) -> Vec<std::ffi::OsString> {
        vec![
            "--data-dir".into(),
            self.data.clone().into(),
            // Code directories go under the test's own directory, never the builder's `~/x100`.
            "--projects-root".into(),
            self.projects_root().into(),
            "--scripts-dir".into(),
            self.scripts.clone().into(),
            "--fake-harness".into(),
            fake_harness.into(),
        ]
    }

    pub fn spawn(&self) -> DaemonProc {
        self.spawn_with(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")))
    }

    /// A daemon to start in the test's own process, as the child process would be started.
    pub fn config(&self) -> x100d::Config {
        let mut config = x100d::Config::new(&self.data);
        config.projects_root = self.projects_root();
        config.scripts_dir = Some(self.scripts.clone());
        config.fake_program = Some(env!("CARGO_BIN_EXE_x100d-fake-harness").into());
        config.sandbox_helper = Some(env!("CARGO_BIN_EXE_x100d-sandbox").into());
        config.no_keychain = true;
        let [(_, docker), (_, glab), (_, gh)] = no_integrations();
        config.glab = glab.into();
        (config.docker, config.gh) = (docker.into(), gh.into());
        config
    }

    /// A daemon whose drivers are started by `fake_harness` instead of the usual program.
    pub fn spawn_with(&self, fake_harness: &Path) -> DaemonProc {
        DaemonProc::spawn(self.daemon_args(fake_harness))
    }

    pub async fn client(&self) -> Client {
        let mut options = Options::new(self.socket(), "test");
        options.startup_timeout = STARTUP;
        let client = Client::connect(options).await.expect("the daemon answers");
        uncontained_if_no_sandbox(&client).await;
        client
    }

    /// The driver processes the daemon has written down, by driver id: one for most drivers,
    /// two for Codex in a terminal.
    pub fn recorded_pids(&self) -> Vec<(String, u32)> {
        self.recorded()
            .into_iter()
            .filter(|(owner, _)| !owner.starts_with("sandbox "))
            .collect()
    }

    /// The processes that hold the agents' sandboxes, which the daemon writes down too.
    pub fn recorded_sandboxes(&self) -> Vec<(String, u32)> {
        self.recorded()
            .into_iter()
            .filter(|(owner, _)| owner.starts_with("sandbox "))
            .collect()
    }

    fn recorded(&self) -> Vec<(String, u32)> {
        let Ok(text) = std::fs::read_to_string(self.data.join("drivers.json")) else {
            return Vec::new();
        };
        let map: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        map.as_object()
            .map(|m| {
                m.iter()
                    .flat_map(|(k, v)| {
                        let entries = v.as_array().cloned().unwrap_or_default();
                        entries
                            .into_iter()
                            .map(move |e| (k.clone(), e["pid"].as_u64().unwrap() as u32))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.keep_stores();
    }
}

/// On a machine that cannot make a sandbox, lets the daemon run drivers without one, so the
/// tests that are not about containment still run. Where one can be made, nothing changes and
/// the drivers stay contained. Tests about containment do not call this: they skip instead.
pub async fn uncontained_if_no_sandbox(client: &Client) {
    if available::sandbox_works() {
        return;
    }
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .expect("the setting is taken");
}

pub struct DaemonProc {
    child: Option<Child>,
}

/// A test's daemon finds no Homebox and no `gh` of the builder's: it is pointed at programs that
/// do not exist, unless the test names its own stand-ins.
pub fn no_integrations() -> [(&'static str, &'static str); 3] {
    [
        (x100d::DOCKER_ENV, "/nonexistent/x100-test/docker"),
        (x100d::GLAB_ENV, "/nonexistent/x100-test/glab"),
        (x100d::GH_ENV, "/nonexistent/x100-test/gh"),
    ]
}

/// A test's daemon makes code directories only where the test says, never in the builder's
/// `~/x100`.
fn own_projects_root(args: &[std::ffi::OsString]) {
    assert!(
        args.iter().any(|a| a == "--projects-root"),
        "a test's daemon needs --projects-root: {args:?}"
    );
}

impl DaemonProc {
    pub fn try_wait(&mut self) -> Option<std::process::ExitStatus> {
        self.child
            .as_mut()
            .and_then(|c| c.try_wait().ok().flatten())
    }

    pub fn spawn(args: Vec<std::ffi::OsString>) -> DaemonProc {
        own_projects_root(&args);
        let child = Command::new(env!("CARGO_BIN_EXE_x100d"))
            .args(args)
            // A test's vault keeps its key in a file in its own data directory, never in the
            // builder's keychain.
            .env(x100d::NO_KEYCHAIN_ENV, "1")
            .envs(no_integrations())
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts");
        DaemonProc { child: Some(child) }
    }

    /// A daemon started from `program`, such as a copy installed in the test's own folder.
    pub fn spawn_program(program: &Path, args: Vec<std::ffi::OsString>) -> DaemonProc {
        own_projects_root(&args);
        let child = Command::new(program)
            .args(args)
            .env(x100d::NO_KEYCHAIN_ENV, "1")
            .envs(no_integrations())
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts");
        DaemonProc { child: Some(child) }
    }

    /// A daemon with the test's environment and `extra` on top.
    pub fn spawn_adding(args: Vec<std::ffi::OsString>, extra: &[(&str, String)]) -> DaemonProc {
        own_projects_root(&args);
        let child = Command::new(env!("CARGO_BIN_EXE_x100d"))
            .args(args)
            .env(x100d::NO_KEYCHAIN_ENV, "1")
            .envs(no_integrations())
            .envs(extra.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts");
        DaemonProc { child: Some(child) }
    }

    /// A daemon with only the environment given, nothing of the test's own but what it names.
    pub fn spawn_in(args: Vec<std::ffi::OsString>, env: &[(String, String)]) -> DaemonProc {
        own_projects_root(&args);
        let child = Command::new(env!("CARGO_BIN_EXE_x100d"))
            .args(args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env(x100d::NO_KEYCHAIN_ENV, "1")
            .envs(no_integrations())
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts");
        DaemonProc { child: Some(child) }
    }

    pub fn pid(&self) -> u32 {
        self.child.as_ref().expect("running").id()
    }

    /// A client of this daemon once it answers, however long a busy machine takes to start it.
    /// [`Env::client`] gives up after a fixed time, which a daemon replaying its log beside a full
    /// load can run past; this one fails only when the daemon has exited without answering.
    pub async fn client(&mut self, env: &Env) -> Client {
        let mut options = Options::new(env.socket(), "test");
        options.startup_timeout = HUNG;
        let (client, mut ready) = Client::start(options);
        let hung = std::time::Instant::now() + HUNG;
        loop {
            match tokio::time::timeout(Duration::from_millis(100), &mut ready).await {
                Ok(answered) => {
                    answered
                        .expect("the client is there")
                        .expect("the daemon answers");
                    break;
                }
                Err(_) => {
                    let child = self.child.as_mut().expect("running");
                    if let Some(status) = child.try_wait().expect("the daemon's status") {
                        panic!("the daemon exited with {status} before it answered");
                    }
                    assert!(
                        std::time::Instant::now() < hung,
                        "hung: the daemon runs and never answered"
                    );
                }
            }
        }
        uncontained_if_no_sandbox(&client).await;
        client
    }

    /// SIGKILL: the daemon can clean up nothing.
    pub fn kill9(&mut self) {
        let mut child = self.child.take().expect("running");
        child.kill().expect("a signal");
        child.wait().expect("reaped");
    }

    /// SIGTERM, and waits for a clean exit.
    pub fn terminate(&mut self) {
        let mut child = self.child.take().expect("running");
        kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).expect("a signal");
        let status = child.wait().expect("reaped");
        assert!(status.success(), "the daemon exited with {status}");
    }
}

impl Drop for DaemonProc {
    fn drop(&mut self) {
        // A test that failed halfway must not leave the daemon running.
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Whether the process is alive. A zombie waiting for its parent to collect it is not.
pub fn running(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// The live processes in a process group.
pub fn group_members(pgid: u32) -> Vec<u32> {
    let out = Command::new("ps")
        .args(["-eo", "pid=,pgid=,stat="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (pid, group, stat) = (f.next()?, f.next()?, f.next()?);
            (group.parse() == Ok(pgid) && !stat.starts_with('Z')).then(|| pid.parse().ok())?
        })
        .collect()
}

pub async fn gone(pids: &[u32]) {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while pids.iter().any(|p| running(*p)) {
        assert!(std::time::Instant::now() < until, "still running: {pids:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Creates a project and waits for the client to hold it.
///
/// These scripts never report or wait. With the daemon's usual limit the CEO would be nudged for
/// three turns before its task is given up; one turn keeps each exchange to the turn a test is
/// about.
pub async fn create_project(client: &Client, env: &Env, name: &str) -> ProjectId {
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(1),
        })
        .await
        .expect("the setting is taken");
    // On a folder of its own, so the CEO works in a worktree from its first turn.
    std::fs::create_dir_all(env.project_dir(name)).expect("the project's folder");
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: env.project_dir(name),
            },
            settings: None,
        })
        .await
        .expect("the project is created")
        .project;
    until(client, project, "the client follows the new project", |p| {
        p.project().map(|_| ())
    })
    .await;
    project
}

pub fn drivers(s: &Snapshot, project: ProjectId) -> Vec<DriverRecord> {
    s.projects
        .get(&project)
        .map(|p| p.drivers().cloned().collect())
        .unwrap_or_default()
}

pub fn ceo_driver(p: &ProjectState) -> Option<&DriverRecord> {
    let ceo = p.project()?.ceo;
    p.agent(ceo)?.drivers.last().and_then(|d| p.driver(*d))
}

pub fn only_driver(s: &Snapshot, project: ProjectId) -> Option<DriverId> {
    drivers(s, project).first().map(|d| d.driver.id)
}

pub fn path(p: &str) -> &Path {
    Path::new(p)
}

/// Every event of `events` that records `action`, oldest first: its proposal and each step, or
/// its one event if the rules let it out at low risk.
pub fn recorded(
    events: &[x100_core::event::ProjectEvent],
    action: x100_core::id::ActionId,
) -> Vec<&'static str> {
    use x100_core::action::{ActionEvent, Ended};
    use x100_core::event::ProjectEvent;
    events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::ActionProposed(a) if a.id == action => Some("proposed"),
            ProjectEvent::Action { action: a, event } if *a == action => Some(match event {
                ActionEvent::Classified(_) => "classified",
                ActionEvent::Allowed => "allowed",
                ActionEvent::Held => "held",
                ActionEvent::Approved => "approved",
                ActionEvent::Denied => "denied",
                ActionEvent::CarriedOut => "carried out",
                ActionEvent::Failed { .. } => "failed",
                ActionEvent::Refused { .. } => "refused",
            }),
            ProjectEvent::RoutineEgress(r) if r.action == action => Some(match r.ended {
                Ended::CarriedOut => "routine, carried out",
                Ended::Failed { .. } => "routine, failed",
            }),
            _ => None,
        })
        .collect()
}
