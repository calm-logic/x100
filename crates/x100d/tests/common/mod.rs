#![allow(dead_code)]

pub mod binary;
pub mod real;

#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;

#[path = "../../../x100-sandbox/tests/common/program.rs"]
pub mod program;

pub mod cards;
mod commit;
mod dump;
mod until;
#[allow(unused_imports)]
pub use commit::{REQUEST, code_dir, commit_files, git, seed_request};
pub use dump::dump;
#[allow(unused_imports)]
pub use until::{HUNG, until, until_while, working};

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use x100_client::{Client, Options};
use x100_core::fold::{ChatItem, LeaseRecord, ProjectState};
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_core::run::Lease;
use x100_core::thread::{InputKind, ItemBody, ThreadAddress, ThreadKey};
use x100_proto::{CreateProject, Snapshot};

pub const WAIT: Duration = Duration::from_secs(30);

pub const STARTUP: Duration = Duration::from_secs(120);

pub fn lead_replied_after(
    project: &ProjectState,
    sent: MessageId,
    matches: impl Fn(&str) -> bool,
) -> Option<()> {
    let chat = project.chat();
    let request = chat.iter().find(|e| e.item == ChatItem::Message(sent))?;
    chat.iter().filter(|e| e.seq > request.seq).find_map(|e| {
        let ChatItem::Message(id) = e.item else {
            return None;
        };
        let m = &project.message(id)?.message;
        (m.route == Route::LeadToBuilder && matches(&m.body)).then_some(())
    })
}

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

pub async fn start_pack(client: &Client, project: ProjectId, lease: Lease) -> Option<String> {
    recorded_input(client, project, lease, InputKind::StartPack).await
}

pub async fn initial_context(client: &Client, project: ProjectId, lease: Lease) -> Option<String> {
    recorded_input(client, project, lease, InputKind::InitialContext).await
}

async fn recorded_input(
    client: &Client,
    project: ProjectId,
    lease: Lease,
    expected: InputKind,
) -> Option<String> {
    let agent = caught_up(client, project).await.lease(lease)?.run.agent;
    let thread = ThreadAddress::Run(ThreadKey::run(agent, lease.run));
    let mut after = None;
    loop {
        let page = client
            .request(x100_proto::ReadThread {
                project,
                thread: thread.clone(),
                after,
                limit: 500,
            })
            .await
            .ok()?;
        let found = page.slice.rows.into_iter().find_map(|r| match r.body {
            ItemBody::Input { kind, text, .. } if r.lease == Some(lease) && kind == expected => {
                Some(text)
            }
            _ => None,
        });
        if found.is_some() || !page.slice.more {
            return found;
        }
        after = page.slice.cursor;
    }
}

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

pub struct Port {
    listener: Option<std::net::TcpListener>,
    _claim: std::fs::File,
}

impl Port {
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
# The project lead's task from the builder needs High, and a connection must meet it.
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1 }

# A turn that is still going when a test kills or stops the daemon.
[[turn]]
when = { input_contains = "SLEEP" }
repeat = true
# The background process stands for whatever a harness started and left running: it stays in the
# connection's process group when the connection itself is gone.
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
when = { input_contains = "FALL OVER\n\n---\n\nYou were cut off before you finished" }
repeat = true
steps = [
  { run = 'a=$(wc -l < heartbeat); sleep 0.5; b=$(wc -l < heartbeat); if [ "$a" = "$b" ]; then echo reaped; else echo alive; fi > at_takeover' },
  { text = "taken over" },
]

[[turn]]
when = { input_contains = "You were cut off before you finished" }
repeat = true
steps = [{ text = "taken over" }]

[[turn]]
when = { input_contains = "FALL OVER" }
repeat = true
steps = [
  { run = '(while true; do echo beat >> heartbeat; sleep 0.05; done) >/dev/null 2>&1 &' },
  { run = 'while [ ! -e go ]; do sleep 0.05; done' },
  { text = "falling over" },
  { crash = 3 },
]

[[turn]]
when = { input_contains = "TOOL" }
repeat = true
steps = [
  { text = "trying a tool" },
  { call = { set_preview = { url = "http://localhost:1" } } },
]

[[turn]]
when = { input_contains = "SAY NOTHING" }
repeat = true
steps = [{ call = { set_preview = { url = "http://localhost:1" } } }]

[[turn]]
when = { input_contains = "SLOW" }
repeat = true
steps = [
  { sleep_ms = 700 },
  { text = "done thinking" },
]

# The last words the project lead writes are its message; the ones before its edit are not.
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { text = "reading the message" },
  { write = "notes/seen.md", content = "seen" },
  { text = "heard: {{input}}" },
  { usage = { input = 100, output = 20, cost_micros = 1234 } },
  { context = 5000 },
]

# Anything else, such as a job waking it, is told to the builder too, as a reply to nothing.
[[turn]]
repeat = true
steps = [
  { text = "reading the input" },
  { write = "notes/seen.md", content = "seen" },
  { text = "heard: {{input}}" },
  { usage = { input = 100, output = 20, cost_micros = 1234 } },
  { context = 5000 },
]
"#;

const KEEP_STORES: &str = "X100_KEEP_STORES";

pub struct Env {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub scripts: PathBuf,
}

impl Env {
    pub fn new() -> Env {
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

    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    pub fn daemon_args(&self, fake_harness: &Path) -> Vec<std::ffi::OsString> {
        vec![
            "--data-dir".into(),
            self.data.clone().into(),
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

    pub fn config(&self) -> x100d::Config {
        let mut config = x100d::Config::new(&self.data);
        config.projects_root = self.projects_root();
        config.scripts_dir = Some(self.scripts.clone());
        config.fake_program = Some(env!("CARGO_BIN_EXE_x100d-fake-harness").into());
        config.sandbox_helper = Some(env!("CARGO_BIN_EXE_x100d-sandbox").into());
        config.no_keychain = true;
        let [(_, docker), (_, glab), (_, gh), (_, ssh)] = no_integrations();
        config.ssh_programs = Some(ssh.into());
        config.glab = glab.into();
        (config.docker, config.gh) = (docker.into(), gh.into());
        config
    }

    pub fn spawn_with(&self, fake_harness: &Path) -> DaemonProc {
        DaemonProc::spawn(self.daemon_args(fake_harness))
    }

    pub async fn client(&self) -> Client {
        let mut options = Options::new(self.socket(), "test");
        options.startup_timeout = STARTUP;
        let client = Client::connect(options).await.expect("the daemon answers");
        uncontained_if_no_sandbox(&client).await;
        without_host_room_floors(&client).await;
        client
    }

    pub fn recorded_pids(&self) -> Vec<(String, u32)> {
        self.recorded()
            .into_iter()
            .filter(|(owner, _)| !owner.starts_with("sandbox "))
            .collect()
    }

    pub fn recorded_sandboxes(&self) -> Vec<(String, u32)> {
        self.recorded()
            .into_iter()
            .filter(|(owner, _)| owner.starts_with("sandbox "))
            .collect()
    }

    fn recorded(&self) -> Vec<(String, u32)> {
        recorded_in(&self.data)
    }
}

fn recorded_in(data: &Path) -> Vec<(String, u32)> {
    let Ok(text) = std::fs::read_to_string(data.join("connections.json")) else {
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

pub fn lease_pids(data: &Path, lease: Lease) -> Vec<u32> {
    recorded_in(data)
        .into_iter()
        .filter(|(owner, _)| *owner == lease.to_string())
        .map(|(_, pid)| pid)
        .collect()
}

pub fn crash(data: &Path, lease: Lease) -> Vec<u32> {
    let pids = lease_pids(data, lease);
    assert!(!pids.is_empty(), "{lease} has a process on record");
    for pid in &pids {
        let _ = nix::sys::signal::killpg(Pid::from_raw(*pid as i32), Signal::SIGKILL);
    }
    pids
}

impl Drop for Env {
    fn drop(&mut self) {
        self.keep_stores();
    }
}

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

pub async fn without_host_room_floors(client: &Client) {
    for setting in [
        x100_core::settings::DaemonSetting::MemoryFloor(x100_core::capacity::ByteCount(0)),
        x100_core::settings::DaemonSetting::DiskFloor(x100_core::capacity::ByteCount(0)),
    ] {
        client
            .request(x100_proto::SetDaemonSetting { setting })
            .await
            .expect("the setting is taken");
    }
}

pub struct DaemonProc {
    child: Option<Child>,
}

pub fn no_integrations() -> [(&'static str, &'static str); 4] {
    [
        (x100d::DOCKER_ENV, "/nonexistent/x100-test/docker"),
        (x100d::GLAB_ENV, "/nonexistent/x100-test/glab"),
        (x100d::GH_ENV, "/nonexistent/x100-test/gh"),
        (x100d::SSH_PROGRAMS_ENV, "/nonexistent/x100-test/ssh"),
    ]
}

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
            .env(x100d::NO_KEYCHAIN_ENV, "1")
            .envs(no_integrations())
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts");
        DaemonProc { child: Some(child) }
    }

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
        without_host_room_floors(&client).await;
        client
    }

    pub fn kill9(&mut self) {
        let mut child = self.child.take().expect("running");
        child.kill().expect("a signal");
        child.wait().expect("reaped");
    }

    pub fn terminate(&mut self) {
        let mut child = self.child.take().expect("running");
        kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).expect("a signal");
        let status = child.wait().expect("reaped");
        assert!(status.success(), "the daemon exited with {status}");
    }
}

impl Drop for DaemonProc {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn running(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    !stat.is_empty() && !stat.starts_with('Z')
}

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

pub async fn create_project(client: &Client, env: &Env, name: &str) -> ProjectId {
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(1),
        })
        .await
        .expect("the setting is taken");
    let dir = std::path::PathBuf::from(env.project_dir(name));
    let fresh = !dir.join(".git").exists();
    std::fs::create_dir_all(&dir).expect("the project's folder");
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: env.project_dir(name),
                name: None,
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
    if fresh {
        commit_files(&dir, &[("specs/request.md", REQUEST)], "The request");
    }
    project
}

pub fn leases(s: &Snapshot, project: ProjectId) -> Vec<LeaseRecord> {
    s.projects
        .get(&project)
        .map(|p| p.leases().cloned().collect())
        .unwrap_or_default()
}

pub fn lead_lease(p: &ProjectState) -> Option<&LeaseRecord> {
    let lead = p.project()?.lead;
    p.agent(lead)?.leases.last().and_then(|d| p.lease(*d))
}

pub fn only_lease(s: &Snapshot, project: ProjectId) -> Option<Lease> {
    leases(s, project).first().map(|d| d.lease)
}

pub fn path(p: &str) -> &Path {
    Path::new(p)
}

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
