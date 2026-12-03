//! A daemon whose program is replaced on disk moves onto the new one by itself, between agent
//! turns: a turn running then ends first, a client connected follows it to the new daemon, a turn
//! that never ends lets the drain's limit apply while no new turn starts, and a held `wait` ends
//! its turn as the daemon drains. One daemon holds the data directory at a time, and an
//! after-merge command that installs the new daemon is recorded once.
//!
//! The daemon runs from a folder of the test's own, as an install puts it. The program installed
//! over it is a script that waits for the test's word before it runs this build's daemon, so the
//! test reads the stores in between, when no daemon runs.

mod common;

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use x100_client::Client;
use x100_core::after_merge::{AfterMerge, AfterMergeOutcome};
use x100_core::driver::{DriverEvent, DriverState, EndReason, Failure, StopReason};
use x100_core::event::{DaemonEvent, ProjectEvent, Upgrade};
use x100_core::fold::ProjectState;
use x100_core::id::{DriverId, ProjectId};
use x100_core::message::Route;
use x100_core::project::SettingChange;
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
  { call = { message = { to = "builder", body = "LONG DONE", attachments = [] } } },
]

# A turn that never ends: a command that runs for ten minutes, which the driver's stall limit
# allows six times the stall timeout.
[[turn]]
when = { input_contains = "FOREVER" }
repeat = true
steps = [
  { text = "starting what never ends" },
  { run = "sleep 600" },
]

# A chief that asks the builder and waits for the answer in its turn.
[[turn]]
when = { input_contains = "\nHOLD ME" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nWaits." } } },
  { call = { raise_task = { title = "HOLD: the work", ask = "HOLD: the work.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
]

[[turn]]
when = { input_contains = "A task for you: HOLD ME" }
steps = [
  { call = { message = { to = "builder", body = "Which way?", attachments = [] } }, save = "question" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [
  { call = { message = { to = "builder", body = "heard: {{input}}", attachments = [] } } },
]
"#;

/// The daemon installed in the test's folder, as `cargo install` puts it, with its sandbox helper
/// beside it.
struct Install {
    bin: PathBuf,
    /// The test's word that the program installed over it may start the daemon.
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

    /// Installs `script` over the daemon's program, by a rename, as an install script does.
    fn replace_with(&self, script: &str) {
        let new = self.bin.join("x100d.new");
        program::write_program(&new, script);
        std::fs::rename(&new, self.program()).expect("the new program is installed");
    }

    /// Installs a program that starts this build's daemon once the test says so, with the
    /// arguments it is given and `extra` after them. It gives up when the test's folder goes, so
    /// a failed test leaves nothing waiting with its output open.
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

/// The daemon a test's daemon started in its place, stopped when the test ends however it ends.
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

    /// Waits until a daemon other than `old` has written its pid, and answers it.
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

    /// SIGTERM, and waits until it has gone.
    async fn stop(&self) {
        if let Some(pid) = self.pid().filter(|p| running(*p)) {
            signal(pid, nix::sys::signal::Signal::SIGTERM);
            gone(&[pid]).await;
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

/// Waits until the old daemon has exited by itself, cleanly.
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

/// The upgrade steps in the daemon's log, read from its store while no daemon runs. Opening it
/// takes the data directory's lock, so it also shows that the old daemon let go of it.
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

/// Waits until the daemon's log, read through `client`, has `want` among its upgrade steps.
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

/// A project's state and events, read from its store while no daemon runs.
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

/// The chief's driver that runs a turn now.
fn chief_running(p: &ProjectState) -> Option<DriverId> {
    let ceo = p.project()?.ceo;
    p.agent(ceo)?
        .drivers
        .iter()
        .filter_map(|d| p.driver(*d))
        .find(|d| d.state == DriverState::Running)
        .map(|d| d.driver.id)
}

fn state_of(p: &ProjectState, driver: DriverId) -> DriverState {
    p.driver(driver)
        .expect("the driver is recorded")
        .state
        .clone()
}

/// Whether the chief told the builder something with `text` in it.
fn said(p: &ProjectState, text: &str) -> bool {
    p.messages()
        .any(|m| m.message.route == Route::CeoToBuilder && m.message.body.contains(text))
}

fn turns_started(events: &[ProjectEvent]) -> usize {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ProjectEvent::Driver {
                    event: DriverEvent::TurnStarted { .. },
                    ..
                }
            )
        })
        .count()
}

#[tokio::test(flavor = "multi_thread")]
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
    let driver = until(&client, project, "the chief's turn runs", chief_running).await;

    install.replace("");
    exits(&mut daemon).await;

    // Between the two daemons: the turn ran to its end, and its driver was warm when it stopped.
    let (p, _) = stored(&env, project);
    assert!(said(&p, "LONG DONE"), "the turn was cut off");
    assert_eq!(
        state_of(&p, driver),
        DriverState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)),
        "the driver was warm when the daemon stopped"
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

    // One daemon: another started on the same data directory gives up at once.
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

    // And it leaves the data directory free when it stops.
    drop(client);
    successor.stop().await;
    let mut again = DaemonProc::spawn(args(&env, &["--fake-clock", "1794000000000"]));
    let client = again.client(&env).await;
    client.request(x100_proto::GetDaemon {}).await.unwrap();
    drop(client);
    again.terminate();
}

#[tokio::test(flavor = "multi_thread")]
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
        "the chief answers on the new daemon",
        |p| said(p, "after the move").then_some(()),
    )
    .await;
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn installing_the_same_program_again_leaves_the_daemon_where_it_is() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    create_project(&client, &env, "same").await;

    // A new file with the running program's bytes, put in place by a rename as an install does.
    let copy = install.bin.join("x100d.new");
    std::fs::copy(env!("CARGO_BIN_EXE_x100d"), &copy).unwrap();
    std::fs::rename(&copy, install.program()).unwrap();
    // Twenty looks at the program on disk.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        daemon.try_wait().is_none(),
        "the daemon stopped for its own program"
    );

    // A program that is new still moves it, so the looks above were made.
    install.go();
    install.replace("");
    exits(&mut daemon).await;
    successor.started(old).await;
    assert_eq!(logged(&client, &started()).await, [pending(), started()]);
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_whose_daemon_moves_onto_another_build_says_so() {
    let env = Env::new();
    let install = Install::new(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let client = daemon.client(&env).await;
    // Another build's program, which here only says how it was started.
    let marks = env.dir.path().join("started-with");
    install.replace_with(&format!("#!/bin/sh\necho \"$@\" > '{}'\n", marks.display()));
    exits(&mut daemon).await;
    let with = std::fs::read_to_string(&marks).expect("the new program was started");
    assert!(
        with.contains(&format!("--data-dir {}", env.data.display()))
            && with
                .trim_end()
                .ends_with(&format!("--upgraded-from {BUILD}")),
        "{with}"
    );

    // The daemon of another build that takes the socket.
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

#[tokio::test(flavor = "multi_thread")]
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
    until(&client, other, "the other chief answers", |p| {
        said(p, "FIRST").then_some(())
    })
    .await;
    client
        .send_chat(forever, "FOREVER", vec![], None)
        .await
        .unwrap();
    let driver = until(
        &client,
        forever,
        "the never-ending turn runs",
        chief_running,
    )
    .await;

    // The new daemon's clock goes on from where the old one's stopped.
    install.replace("--fake-clock 1794000362000");
    logged(&client, &pending()).await;
    let at = |secs: u64| START + Duration::from_secs(secs);
    client.request(SetClock { at: at(61) }).await.unwrap();
    let draining = Upgrade::Draining { turns: 1 };
    logged(&client, &draining).await;
    // Draining: what reaches the other chief now waits for the next daemon.
    client
        .send_chat(other, "SECOND", vec![], None)
        .await
        .unwrap();
    // Past the stall timeout after the drain began, the turn stops with the daemon.
    client.request(SetClock { at: at(61 + 301) }).await.unwrap();
    exits(&mut daemon).await;

    let (p, _) = stored(&env, forever);
    assert_eq!(
        state_of(&p, driver),
        DriverState::Failed(Failure::DaemonRestarted),
        "the never-ending turn was stopped at the drain's limit"
    );
    let (p, events) = stored(&env, other);
    assert_eq!(turns_started(&events), 1, "no turn started while draining");
    let ceo = p.project().unwrap().ceo;
    assert_eq!(p.agent(ceo).unwrap().inbox.waiting().count(), 1);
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

#[tokio::test(flavor = "multi_thread")]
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
    let driver = until(&client, project, "the chief holds its wait", |p| {
        let ceo = p.project()?.ceo;
        let waits = !p.agent(ceo)?.waits.is_empty();
        chief_running(p).filter(|_| waits)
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
    let ceo = client.project(project).unwrap().project().unwrap().ceo;
    let answered = client
        .request(x100_proto::ReadTranscript {
            project,
            agent: ceo,
            after: None,
            limit: 1000,
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .any(|e| {
            matches!(&e.entry.item, x100_core::transcript::Item::ToolResult { output, .. }
                if output.contains("end the turn now"))
        });
    assert!(answered, "the held wait was told to end the turn");
    let p = caught_up(&client, project).await;
    assert_eq!(
        state_of(&p, driver),
        DriverState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)),
        "the turn ended before the daemon stopped"
    );
    drop(client);
    successor.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_after_merge_command_that_installs_the_daemon_is_recorded_once_by_the_new_one() {
    let env = Env::new();
    let install = Install::new(&env);
    let successor = Successor::of(&env);
    let mut daemon = install.spawn(args(&env, &[]));
    let old = daemon.pid();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "site").await;
    install.go();
    // Installs this build's daemon over the running one, as `make install` would, then waits for
    // the test's word.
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
