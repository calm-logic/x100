mod common;

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use x100_client::{Client, ClientError};
use x100_core::after_merge::{AfterMerge, AfterMergeOutcome};
use x100_core::event::{DaemonEvent, ProjectEvent, Upgrade};
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::message::Route;
use x100_core::project::SettingChange;
use x100_core::run::{EndReason, Failure, Lease, LeaseEvent, LeaseState, StopReason};
use x100_core::settings::DaemonSetting;
use x100_core::time::{FakeClock, Timestamp};
use x100_proto::{BUILD, SetClock, SetDaemonSetting};

const START: Timestamp = Timestamp::from_millis(1_794_000_000_000);

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"
supports = { holds_calls = true }

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# A turn that runs a few seconds, then says so.
[[turn]]
when = { input_contains = "LONG" }
repeat = true
steps = [
  { text = "working" },
  { sleep_ms = 4000 },
  { text = "LONG DONE" },
]

# A turn that never ends: a command that runs for ten minutes, which the connection's stall limit
# allows six times the stall timeout.
[[turn]]
when = { input_contains = "FOREVER" }
repeat = true
steps = [
  { text = "starting what never ends" },
  { run = "sleep 600" },
]

# A project lead that asks the builder and waits for the answer in its turn.
[[turn]]
when = { input_contains = "\nHOLD ME" }
steps = [
  { call = { task = { raise = { title = "HOLD: the work", ask = "HOLD: the work.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { ask = { text = "Which way?", header = "Way", options = [{ label = "Left", description = "Go with left." }, { label = "Right", description = "Go with right." }] } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [
  { text = "heard: {{input}}" },
]
"#;

struct Install {
    bin: PathBuf,
    go: PathBuf,
}

impl Install {
    fn new(env: &Env) -> Install {
        let bin = env.dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, built) in [
            ("x100d", env!("CARGO_BIN_EXE_x100d")),
            ("x100d-sandbox", env!("CARGO_BIN_EXE_x100d-sandbox")),
        ] {
            std::fs::hard_link(built, bin.join(name)).expect("the program is installed");
        }
        let go = env.dir.path().join("go");
        Install { bin, go }
    }

    fn program(&self) -> PathBuf {
        self.bin.join("x100d")
    }

    fn replace_with(&self, script: &str) {
        let new = self.bin.join("x100d.new");
        program::write_program(&new, script);
        std::fs::rename(&new, self.program()).expect("the new program is installed");
    }

    fn replace(&self, extra: &str) {
        let script = format!(
            "#!/bin/sh\nwhile [ ! -e '{go}' ]; do [ -d '{bin}' ] || exit 1; sleep 0.05; done\nexec \
             '{daemon}' \"$@\" {extra}\n",
            go = self.go.display(),
            bin = self.bin.display(),
            daemon = env!("CARGO_BIN_EXE_x100d"),
        );
        self.replace_with(&script);
    }

    fn go(&self) {
        std::fs::write(&self.go, "").unwrap();
    }

    fn spawn(&self, args: Vec<std::ffi::OsString>) -> DaemonProc {
        DaemonProc::spawn_program(&self.program(), args)
    }
}

struct Successor {
    pid_file: PathBuf,
}

impl Successor {
    fn of(env: &Env) -> Successor {
        Successor {
            pid_file: env.data.join("x100d.pid"),
        }
    }

    fn pid(&self) -> Option<u32> {
        std::fs::read_to_string(&self.pid_file)
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    async fn started(&self, old: u32) -> u32 {
        let until = Instant::now() + HUNG;
        loop {
            if let Some(pid) = self.pid().filter(|p| *p != old && running(*p)) {
                return pid;
            }
            assert!(Instant::now() < until, "no new daemon started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn stop(&self) {
        if let Some(pid) = self.pid().filter(|p| running(*p)) {
            signal(pid, nix::sys::signal::Signal::SIGTERM);
            gone_within(&[pid], WAIT * 4).await;
        }
    }
}

impl Drop for Successor {
    fn drop(&mut self) {
        if let Some(pid) = self.pid().filter(|p| running(*p)) {
            signal(pid, nix::sys::signal::Signal::SIGKILL);
        }
    }
}

fn signal(pid: u32, signal: nix::sys::signal::Signal) {
    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), signal);
}

async fn exits(daemon: &mut DaemonProc) {
    let until = Instant::now() + HUNG;
    loop {
        if let Some(status) = daemon.try_wait() {
            assert!(status.success(), "the old daemon exited with {status}");
            return;
        }
        assert!(Instant::now() < until, "the old daemon never stopped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn steps_stored(env: &Env) -> Vec<Upgrade> {
    let log = x100_store::open_daemon_log(&env.data, fake_clock())
        .expect("no daemon holds the data directory");
    upgrades(log.read_after(None, usize::MAX).unwrap())
}

fn upgrades(events: Vec<x100_core::event::Envelope<DaemonEvent>>) -> Vec<Upgrade> {
    events
        .into_iter()
        .filter_map(|e| match e.event {
            DaemonEvent::Upgrade(u) => Some(u),
            _ => None,
        })
        .collect()
}

async fn logged(client: &Client, want: &Upgrade) -> Vec<Upgrade> {
    let until = Instant::now() + HUNG;
    loop {
        let page = client
            .request(x100_proto::ReadLog {
                log: x100_proto::LogId::Daemon,
                page: x100_proto::Page::OldestFirst {
                    after: None,
                    limit: 1000,
                },
            })
            .await;
        if let Ok(x100_proto::LogPage::Daemon { events }) = page {
            let steps = upgrades(events);
            if steps.contains(want) {
                return steps;
            }
        }
        assert!(
            Instant::now() < until,
            "the daemon's log never had {want:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn fake_clock() -> Arc<dyn x100_core::time::Clock> {
    Arc::new(FakeClock::new(START))
}

fn stored(env: &Env, project: ProjectId) -> (ProjectState, Vec<ProjectEvent>) {
    let store =
        x100_store::ProjectStore::open(&x100_store::project_dir(&env.data, project), fake_clock())
            .expect("the project's store opens");
    let state = store.log.with_state(ProjectState::clone);
    let events = store.log.read_after(None, usize::MAX).unwrap();
    (state, events.into_iter().map(|e| e.event).collect())
}

fn pending() -> Upgrade {
    Upgrade::Pending {
        build: BUILD.into(),
    }
}

fn started() -> Upgrade {
    Upgrade::Started {
        from: BUILD.into(),
        to: BUILD.into(),
    }
}

fn args(env: &Env, extra: &[&str]) -> Vec<std::ffi::OsString> {
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--upgrade-check-ms", "100"].map(Into::into));
    args.extend(extra.iter().map(Into::into));
    args
}

fn lead_running(p: &ProjectState) -> Option<Lease> {
    let lead = p.project()?.lead;
    p.agent(lead)?
        .leases
        .iter()
        .filter_map(|d| p.lease(*d))
        .find(|d| d.state == LeaseState::Running)
        .map(|d| d.lease)
}

fn state_of(p: &ProjectState, lease: Lease) -> LeaseState {
    p.lease(lease)
        .expect("the connection is recorded")
        .state
        .clone()
}

fn said(p: &ProjectState, text: &str) -> bool {
    p.messages()
        .any(|m| m.message.route == Route::LeadToBuilder && m.message.body.contains(text))
}

fn turns_started(events: &[ProjectEvent]) -> usize {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ProjectEvent::Lease {
                    event: LeaseEvent::TurnStarted { .. },
                    ..
                }
            )
        })
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_running_when_the_program_is_replaced_ends_before_the_daemon_moves_onto_it() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &["--fake-clock", "1794000000000"]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "long").await;
    client
        .send_chat(project, "LONG work", vec![], None)
        .await
        .unwrap();
    let lease = until(
        &client,
        project,
        "the project lead's turn runs",
        lead_running,
    )
    .await;

    install.replace("");
    exits(&mut daemon).await;

    let (p, _) = stored(&env, project);
    assert!(said(&p, "LONG DONE"), "the turn was cut off");
    assert_eq!(
        state_of(&p, lease),
        LeaseState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)),
        "the connection was warm when the daemon stopped"
    );
    assert_eq!(steps_stored(&env), [pending()]);

    install.go();
    let new = successor.started(old).await;
    assert_eq!(logged(&client, &started()).await, [pending(), started()]);
    client
        .request(x100_proto::GetDaemon {})
        .await
        .expect("the client follows the new daemon");
    assert_eq!(client.stale(), None);

    let mut second = DaemonProc::spawn(args(&env, &["--fake-clock", "1794000000000"]));
    let until = Instant::now() + HUNG;
    let status = loop {
        if let Some(status) = second.try_wait() {
            break status;
        }
        assert!(Instant::now() < until, "a second daemon kept running");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(!status.success(), "a second daemon ran beside the first");
    assert!(running(new) && !running(old));

    drop(client);
    successor.stop().await;
    let mut again = DaemonProc::spawn(args(&env, &["--fake-clock", "1794000000000"]));
    let client = again.client(&env).await;
    client.request(x100_proto::GetDaemon {}).await.unwrap();
    drop(client);
    again.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_a_client_and_no_turn_the_daemon_moves_at_once_and_the_client_follows_it() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "idle").await;
    let mut changes = client.changes();

    install.go();
    install.replace("");
    exits(&mut daemon).await;
    successor.started(old).await;
    assert_eq!(logged(&client, &started()).await, [pending(), started()]);
    let mut dropped = false;
    while let Ok(change) = changes.try_recv() {
        dropped |= change == x100_client::Change::Connection { connected: false };
    }
    assert!(dropped, "the client lost the old daemon");
    client
        .wait_for(WAIT, |_| client.stale().is_none().then_some(()))
        .await
        .expect("the client follows the new daemon");
    client
        .send_chat(project, "after the move", vec![], None)
        .await
        .expect("the new daemon takes a message");
    until(
        &client,
        project,
        "the project lead answers on the new daemon",
        |p| said(p, "after the move").then_some(()),
    )
    .await;
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installing_the_same_program_again_leaves_the_daemon_where_it_is() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    create_project(&client, &env, "same").await;

    let copy = install.bin.join("x100d.new");
    std::fs::copy(env!("CARGO_BIN_EXE_x100d"), &copy).unwrap();
    std::fs::rename(&copy, install.program()).unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        daemon.try_wait().is_none(),
        "the daemon stopped for its own program"
    );

    install.go();
    install.replace("");
    exits(&mut daemon).await;
    successor.started(old).await;
    assert_eq!(logged(&client, &started()).await, [pending(), started()]);
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_whose_daemon_moves_onto_another_build_says_so() {
    let env = Env::new();
    let install = Install::new(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let client = daemon.client(&env).await;
    let marks = env.dir.path().join("started-with");
    install.replace_with(&format!("#!/bin/sh\necho \"$@\" > '{}'\n", marks.display()));
    exits(&mut daemon).await;
    let mut with = String::new();
    for _ in 0..400 {
        with = std::fs::read_to_string(&marks).unwrap_or_default();
        if with.ends_with('\n') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!with.is_empty(), "the new program was started");
    assert!(
        with.contains(&format!("--data-dir {}", env.data.display()))
            && with
                .trim_end()
                .ends_with(&format!("--upgraded-from {BUILD}")),
        "{with}"
    );

    old_daemon::old_daemon(&env.socket());
    let stale = client
        .wait_for(WAIT, |_| {
            client
                .stale()
                .filter(|s| matches!(s, x100_client::link::Stale::OtherBuild(_)))
        })
        .await
        .expect("the client says the daemon is another build");
    assert!(
        stale
            .says(x100_client::link::RESTART_MCP)
            .starts_with("The daemon now runs another build"),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_never_ends_lets_the_drain_end_it_and_no_turn_starts_meanwhile() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &["--fake-clock", "1794000000000"]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    client
        .request(SetDaemonSetting {
            setting: DaemonSetting::UpgradeWait(Duration::from_secs(60)),
        })
        .await
        .unwrap();
    let forever = create_project(&client, &env, "forever").await;
    let other = create_project(&client, &env, "other").await;
    client
        .send_chat(other, "FIRST", vec![], None)
        .await
        .unwrap();
    until(&client, other, "the other project lead answers", |p| {
        said(p, "FIRST").then_some(())
    })
    .await;
    client
        .send_chat(forever, "FOREVER", vec![], None)
        .await
        .unwrap();
    let lease = until(&client, forever, "the never-ending turn runs", lead_running).await;

    install.replace("--fake-clock 1794000362000");
    logged(&client, &pending()).await;
    let at = |secs: u64| START + Duration::from_secs(secs);
    client.request(SetClock { at: at(61) }).await.unwrap();
    let draining = Upgrade::Draining { turns: 1 };
    logged(&client, &draining).await;
    client
        .send_chat(other, "SECOND", vec![], None)
        .await
        .unwrap();
    let last = client.request(SetClock { at: at(61 + 301) }).await;
    assert!(
        matches!(last, Ok(_) | Err(ClientError::Disconnected)),
        "{last:?}"
    );
    exits(&mut daemon).await;

    let (p, _) = stored(&env, forever);
    assert_eq!(
        state_of(&p, lease),
        LeaseState::Failed(Failure::DaemonRestarted),
        "the never-ending turn was stopped at the drain's limit"
    );
    let (p, events) = stored(&env, other);
    assert_eq!(turns_started(&events), 1, "no turn started while draining");
    let lead = p.project().unwrap().lead;
    assert_eq!(p.agent(lead).unwrap().inbox.waiting().count(), 1);
    assert_eq!(steps_stored(&env), [pending(), draining.clone()]);

    install.go();
    successor.started(old).await;
    logged(&client, &started()).await;
    until(
        &client,
        other,
        "the new daemon answers the second message",
        |p| said(p, "SECOND").then_some(()),
    )
    .await;
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_wait_ends_its_turn_when_the_daemon_drains() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    client
        .request(SetDaemonSetting {
            setting: DaemonSetting::UpgradeWait(Duration::ZERO),
        })
        .await
        .unwrap();
    let project = create_project(&client, &env, "hold").await;
    client
        .send_chat(project, "HOLD ME", vec![], None)
        .await
        .unwrap();
    let lease = until(&client, project, "the project lead holds its wait", |p| {
        let lead = p.project()?.lead;
        let waits = !p.agent(lead)?.waits.is_empty();
        lead_running(p).filter(|_| waits)
    })
    .await;

    install.go();
    install.replace("");
    exits(&mut daemon).await;
    successor.started(old).await;
    let steps = logged(&client, &started()).await;
    assert_eq!(
        steps,
        [pending(), Upgrade::Draining { turns: 1 }, started()]
    );
    let lead = client.project(project).unwrap().project().unwrap().lead;
    let answered = x100_client::thread_view::read_agent_items(&client, project, lead)
        .await
        .unwrap()
        .into_iter()
        .any(|e| {
            matches!(&e.body, x100_core::thread::ItemBody::ToolResult { output, .. }
                if output.contains("Stop here: make no more tool calls"))
        });
    assert!(answered, "the held wait was told to stop");
    let p = caught_up(&client, project).await;
    assert_eq!(
        state_of(&p, lease),
        LeaseState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)),
        "the turn ended before the daemon stopped"
    );
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_after_merge_command_that_installs_the_daemon_is_recorded_once_by_the_new_one() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "site").await;
    install.go();
    let marks = env.dir.path().join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let new = install.bin.join("x100d.next");
    program::write_program(
        &new,
        &format!("#!/bin/sh\nexec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_x100d")),
    );
    let command = format!(
        "cp '{new}' '{bin}.tmp' && mv -f '{bin}.tmp' '{bin}'\nwhile [ ! -e '{done}' ]; do [ -d \
         '{marks}' ] || exit 1; sleep 0.05; done\necho installed",
        new = new.display(),
        bin = install.program().display(),
        done = marks.join("finish").display(),
        marks = marks.display(),
    );
    client
        .change_setting(
            project,
            SettingChange::AfterMerge(Some(AfterMerge {
                on_host: true,
                ..AfterMerge::new(command)
            })),
        )
        .await
        .expect("the builder sets it");
    client
        .request(x100_proto::RunAfterMerge { project })
        .await
        .expect("it runs");

    exits(&mut daemon).await;
    successor.started(old).await;
    logged(&client, &started()).await;
    std::fs::write(marks.join("finish"), "").unwrap();
    let under_way = |p: &ProjectState| p.project().is_some_and(|p| p.after_merge.running.is_some());
    let last = until_while(
        &client,
        project,
        "the run is recorded ended",
        under_way,
        |p| {
            let r = &p.project()?.after_merge;
            r.running.is_none().then(|| r.last.clone())?
        },
    )
    .await;
    assert_eq!(last.outcome, AfterMergeOutcome::Passed);
    drop(client);
    successor.stop().await;

    let (_, events) = stored(&env, project);
    let started = events
        .iter()
        .filter(|e| matches!(e, ProjectEvent::AfterMergeStarted(_)))
        .count();
    let ended: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::AfterMergeFinished { output, .. } => Some(output.clone()),
            _ => None,
        })
        .collect();
    assert_eq!((started, ended.len()), (1, 1), "{ended:?}");
    assert!(ended[0].contains("installed"), "{ended:?}");
}

#[cfg(target_os = "linux")]
mod installer {
    use super::*;

    struct World {
        env: Env,
        install: Install,
        daemon: DaemonProc,
        project: ProjectId,
        events: usize,
    }

    impl World {
        async fn new() -> World {
            let env = Env::new();
            let install = Install::new(&env);
            let mut daemon = install.spawn(args(&env, &[]));
            let client = daemon.client(&env).await;
            let project = create_project(&client, &env, "site").await;
            let events = log_length(&client, project).await;
            World {
                env,
                install,
                daemon,
                project,
                events,
            }
        }

        fn built(&self, daemon: &[u8]) -> PathBuf {
            built(&self.env, daemon)
        }

        async fn run(&self, built: &Path, action: &str) -> (bool, String) {
            let state = self.env.dir.path().join("state");
            said(installer(
                built,
                action,
                &self.install.bin,
                &self.env.data,
                &state,
                10,
            ))
            .await
        }

        fn installed(&self) -> Vec<u8> {
            std::fs::read(self.install.program()).unwrap()
        }

        fn store_an_event_no_build_knows(&self) {
            let store = format!("projects/{}/store.sqlite", self.project);
            let add = "import sqlite3, sys\nwith sqlite3.connect(sys.argv[1]) as db:\n    \
                       db.execute(\"INSERT INTO events (seq, at, by, event) SELECT max(seq) + 1, \
                       max(at), by, ? FROM events\", (sys.argv[2],))";
            let added = std::process::Command::new("python3")
                .args(["-c", add])
                .arg(self.env.data.join(store))
                .arg("{\"an_event_no_build_knows\":{}}")
                .status()
                .unwrap();
            assert!(added.success());
        }

        fn keep_a_terminal_recording(&self) {
            let store = format!("projects/{}/store.sqlite", self.project);
            let add = "import sqlite3, sys\nwith sqlite3.connect(sys.argv[1]) as db:\n    \
                       db.execute(\"INSERT INTO terminal VALUES ('lse', 0, '{}')\")";
            let added = std::process::Command::new("python3")
                .args(["-c", add])
                .arg(self.env.data.join(store))
                .status()
                .unwrap();
            assert!(added.success());
        }

        fn saved_build(&self) -> PathBuf {
            let versions = self.env.dir.path().join("state/versions");
            let mut saved = std::fs::read_dir(versions).unwrap();
            saved.next().unwrap().unwrap().path()
        }

        async fn still_whole(&self) {
            let client = self.env.client().await;
            assert!(log_length(&client, self.project).await >= self.events);
        }
    }

    fn built(env: &Env, daemon: &[u8]) -> PathBuf {
        let built = env.dir.path().join("built");
        std::fs::create_dir_all(&built).unwrap();
        for (name, program) in [
            ("x100d-sandbox", env!("CARGO_BIN_EXE_x100d-sandbox")),
            (
                "x100d-fake-harness",
                env!("CARGO_BIN_EXE_x100d-fake-harness"),
            ),
            ("x100-app", env!("CARGO_BIN_EXE_x100d")),
        ] {
            std::fs::copy(program, built.join(name)).unwrap();
        }
        let copied = built.join("x100d");
        std::fs::copy(env!("CARGO_BIN_EXE_x100d"), &copied).unwrap();
        std::fs::write(&copied, daemon).unwrap();
        built
    }

    fn installer(
        built: &Path,
        action: &str,
        programs: &Path,
        data: &Path,
        state: &Path,
        silence: u64,
    ) -> tokio::process::Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.py");
        let mut command = tokio::process::Command::new("python3");
        command
            .arg(script)
            .args([action, "--no-windows", "--commit", "0123456789abcdef"])
            .args(["--wait", "60", "--silence"])
            .arg(silence.to_string())
            .arg("--built")
            .arg(built)
            .arg("--programs")
            .arg(programs)
            .arg("--data")
            .arg(data)
            .arg("--state")
            .arg(state);
        command
    }

    async fn said(mut installer: tokio::process::Command) -> (bool, String) {
        let out = installer.output().await.expect("python3 runs");
        let said = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    async fn log_length(client: &Client, project: ProjectId) -> usize {
        client
            .request(x100_proto::ReadLog {
                log: x100_proto::LogId::Project(project),
                page: x100_proto::Page::OldestFirst {
                    after: None,
                    limit: 1000,
                },
            })
            .await
            .map(|page| match page {
                x100_proto::LogPage::Project { events } => events.len(),
                _ => panic!("another log"),
            })
            .expect("the log is read")
    }

    fn another_build() -> Vec<u8> {
        let mut program = std::fs::read(env!("CARGO_BIN_EXE_x100d")).unwrap();
        program.extend(b"another build");
        program
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_installer_moves_the_daemon_onto_a_new_build_and_can_put_the_old_one_back() {
        if available::skip_without_sandbox() {
            return;
        }
        let mut world = World::new().await;
        let successor = Successor::of(&world.env);
        let (old, first) = (world.installed(), world.daemon.pid());
        let built = world.built(&another_build());
        let (ok, said) = world.run(&built, "install").await;
        assert!(ok, "{said}");
        assert!(said.contains("kept every row"), "{said}");
        exits(&mut world.daemon).await;
        assert!(world.installed() == another_build());
        let second = successor.started(first).await;
        world.still_whole().await;

        let (ok, said) = world.run(&built, "restore").await;
        assert!(ok, "{said}");
        assert!(world.installed() == old);
        successor.started(second).await;
        world.still_whole().await;
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_earlier_build_that_cannot_read_the_data_of_now_is_not_put_back() {
        if available::skip_without_sandbox() {
            return;
        }
        let mut world = World::new().await;
        let successor = Successor::of(&world.env);
        let first = world.daemon.pid();
        let built = world.built(&another_build());
        let (ok, said) = world.run(&built, "install").await;
        assert!(ok, "{said}");
        exits(&mut world.daemon).await;
        let second = successor.started(first).await;
        world.store_an_event_no_build_knows();

        let (ok, said) = world.run(&built, "restore").await;
        assert!(!ok, "{said}");
        assert!(said.contains("It was not put back"), "{said}");
        assert!(world.installed() == another_build());
        assert!(running(second));
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_daemon_that_hangs_without_a_pid_file_is_ended_for_the_earlier_build() {
        if available::skip_without_sandbox() {
            return;
        }
        let mut world = World::new().await;
        let successor = Successor::of(&world.env);
        let (old, first) = (world.installed(), world.daemon.pid());
        let built = world.built(&another_build());
        let (ok, said) = world.run(&built, "install").await;
        assert!(ok, "{said}");
        exits(&mut world.daemon).await;
        let second = successor.started(first).await;
        signal(second, nix::sys::signal::Signal::SIGSTOP);
        std::fs::remove_file(&successor.pid_file).unwrap();

        let (ok, said) = world.run(&built, "restore").await;
        assert!(ok, "{said}");
        assert!(!running(second));
        assert!(world.installed() == old);
        successor.started(second).await;
        world.still_whole().await;
        let (ok, said) = world.run(&built, "restore").await;
        assert!(!ok && said.contains("no install is left"), "{said}");
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_interrupted_install_is_undone_before_the_next_one() {
        if available::skip_without_sandbox() {
            return;
        }
        let mut world = World::new().await;
        let successor = Successor::of(&world.env);
        let (old, first) = (world.installed(), world.daemon.pid());
        let built = world.built(&another_build());
        let (ok, said) = world.run(&built, "install").await;
        assert!(ok, "{said}");
        exits(&mut world.daemon).await;
        let second = successor.started(first).await;
        std::fs::remove_file(world.install.bin.join("x100d-sandbox")).unwrap();
        let unfinished = world.env.dir.path().join("state/unfinished");
        std::fs::write(&unfinished, world.saved_build().to_str().unwrap()).unwrap();

        let built = world.built(b"#!/bin/sh\nexit 1\n");
        let (ok, said) = world.run(&built, "install").await;
        assert!(!ok, "{said}");
        assert!(said.contains("interrupted"), "{said}");
        assert!(said.contains("Nothing was installed"), "{said}");
        assert!(world.installed() == old);
        assert!(world.install.bin.join("x100d-sandbox").exists());
        assert!(!unfinished.exists());
        successor.started(second).await;
        world.still_whole().await;
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_build_that_drops_a_recording_from_a_copy_is_never_installed() {
        if available::skip_without_sandbox() {
            return;
        }
        let world = World::new().await;
        world.keep_a_terminal_recording();
        let old = world.installed();
        let drops = "#!/bin/sh\npython3 -c 'import glob, sqlite3, sys\nfor p in glob.glob(sys.argv[1] \
                     + \"/projects/*/store.sqlite\"):\n    with sqlite3.connect(p) as db:\n        \
                     db.execute(\"DELETE FROM terminal\")' \"$2\"\nexec \"$(dirname \"$0\")/x100-app\" \
                     \"$@\"\n";
        let built = world.built(drops.as_bytes());
        let (ok, said) = world.run(&built, "install").await;
        assert!(!ok, "{said}");
        assert!(
            said.contains("dropped 0 projects and 1 stored rows"),
            "{said}"
        );
        assert!(world.installed() == old);
        assert!(running(world.daemon.pid()));
        let built = world.built(&another_build());
        let successor = Successor::of(&world.env);
        let (ok, said) = world.run(&built, "install").await;
        assert!(ok, "{said}");
        successor.started(world.daemon.pid()).await;
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_first_install_starts_a_daemon() {
        let env = Env::new();
        let fresh = env.dir.path().join("fresh");
        let (programs, data) = (fresh.join("bin"), fresh.join("data"));
        let successor = Successor {
            pid_file: data.join("x100d.pid"),
        };
        let built = built(&env, &another_build());
        let tools = env.dir.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        for tool in ["python3", "git", "bwrap", "systemd-run", "true", "sh"] {
            std::os::unix::fs::symlink(Path::new("/usr/bin").join(tool), tools.join(tool)).unwrap();
        }
        let mut installer = installer(
            &built,
            "install",
            &programs,
            &data,
            &fresh.join("state"),
            20,
        );
        installer
            .env("HOME", &fresh)
            .env("PATH", &tools)
            .env("X100_NO_KEYCHAIN", "1");
        let (ok, said) = said(installer).await;
        assert!(ok, "{said}");
        assert!(std::fs::read(programs.join("x100d")).unwrap() == another_build());
        assert!(successor.pid().is_some_and(running));
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_build_that_does_not_start_is_replaced_by_the_one_that_worked() {
        if available::skip_without_sandbox() {
            return;
        }
        let mut world = World::new().await;
        let successor = Successor::of(&world.env);
        let (old, first) = (world.installed(), world.daemon.pid());
        let only_on_a_copy = "#!/bin/sh\ncase \"$*\" in *x100-try-*) exec \"$(dirname \"$0\")/x100-app\" \
                              \"$@\";; esac\nexit 1\n";
        let built = world.built(only_on_a_copy.as_bytes());
        let (ok, said) = world.run(&built, "install").await;
        assert!(!ok, "{said}");
        assert!(said.contains("RESTORED"), "{said}");
        exits(&mut world.daemon).await;
        assert!(world.installed() == old);
        successor.started(first).await;
        world.still_whole().await;
        successor.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_build_that_fails_on_a_copy_of_the_data_is_never_installed() {
        if available::skip_without_sandbox() {
            return;
        }
        let world = World::new().await;
        let old = world.installed();
        let built = world.built(b"#!/bin/sh\necho broken\nexit 1\n");
        let (ok, said) = world.run(&built, "install").await;
        assert!(!ok, "{said}");
        assert!(said.contains("Nothing was installed"), "{said}");
        assert!(said.contains("broken"), "{said}");
        assert!(world.installed() == old);
        assert!(running(world.daemon.pid()));
        world.still_whole().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_daemon_that_is_starting_gets_longer_than_one_that_hangs() {
        let dir = tempfile::tempdir().unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.py");
        let check = r#"
import importlib.util, pathlib, socket, sys, types

spec = importlib.util.spec_from_file_location("install", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

root = pathlib.Path(sys.argv[2])
(root / "before").mkdir()
(root / "before/arguments.json").write_text("[]")

daemon = mod.Daemon(root)
daemon.holder = lambda: 7
assert daemon.starting(), "no socket yet"
with socket.socket(socket.AF_UNIX) as listener:
    listener.bind(str(daemon.socket))
    listener.listen()
    assert not daemon.starting(), "it listens"
assert daemon.starting(), "the socket is an ended daemon's"
daemon.holder = lambda: None
assert not daemon.starting(), "no daemon holds the data"

opts = types.SimpleNamespace(
    programs=root, data=root, state=root, windows=False, wait=10_000, silence=90, host_tests=False
)

def waits(starts_for, answers_at, earlier=(0, 0)):
    now = [1000.0]
    mod.time.monotonic = lambda: now[0]
    mod.time.sleep = lambda seconds: now.__setitem__(0, now[0] + seconds)
    since = lambda: now[0] - 1000.0
    earlier_answers = lambda: earlier[0] <= since() < earlier[1]
    inst = mod.Installer(opts)
    inst.daemon = types.SimpleNamespace(
        pid=lambda: 7,
        holder=lambda: 7,
        runs=lambda program: since() >= answers_at,
        answers=lambda: set() if since() >= answers_at or earlier_answers() else None,
        starting=lambda: since() < starts_for and not earlier_answers(),
    )
    try:
        inst._until_it_runs(root / "before")
        return None
    except mod.Refused as refused:
        return round(since()), str(refused)

assert waits(400, 400) is None
assert waits(400, 480) is None
assert waits(0, 80) is None
assert waits(630, 630, earlier=(10, 610)) is None, "the earlier daemon was starting too"
hung, said = waits(0, 5000)
assert 90 <= hung <= 92 and "answered" in said, (hung, said)
hung, said = waits(400, 5000)
assert 490 <= hung <= 492 and "answered" in said, (hung, said)
hung, said = waits(5000, 5000)
assert 450 <= hung <= 452 and "still starting" in said, (hung, said)
"#;
        let output = tokio::process::Command::new("python3")
            .args(["-c", check])
            .arg(script)
            .arg(dir.path())
            .output()
            .await
            .expect("python3 runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_saves_of_the_same_commit_in_one_second_keep_distinct_ordered_backups() {
        let dir = tempfile::tempdir().unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.py");
        let check = r#"
import importlib.util, pathlib, sys, types

spec = importlib.util.spec_from_file_location("install", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

root = pathlib.Path(sys.argv[2])
for name in ("programs", "data", "state/versions"):
    (root / name).mkdir(parents=True, exist_ok=True)
(root / "programs/x100d").write_bytes(b"v1")

opts = types.SimpleNamespace(
    programs=root / "programs",
    data=root / "data",
    state=root / "state",
    windows=False,
    wait=60,
    silence=3,
    host_tests=False,
)
inst = mod.Installer(opts)
inst.daemon.pid = lambda: None
inst.daemon.arguments = lambda: []

times = iter([1_800_000_000_123_456_789] * 2 + [1_800_000_000_123_456_790, 1_800_000_000_200_000_000])
mod.time.time_ns = lambda: next(times)

saved = [inst._save("0123456789abcdef") for _ in range(4)]
assert len(set(saved)) == 4, saved
names = [p.name for p in saved]
assert names == sorted(names), names

inst._forget_old_versions()
kept = sorted(p.name for p in (root / "state/versions").glob("*-before-*"))
assert kept == names[-mod.VERSIONS_KEPT:], (kept, names)
"#;
        let out = tokio::process::Command::new("python3")
            .args(["-c", check])
            .arg(&script)
            .arg(dir.path())
            .output()
            .await
            .expect("python3 runs");
        assert!(
            out.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
