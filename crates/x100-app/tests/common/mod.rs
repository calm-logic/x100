//! A real `x100d` as a child process on the fake clock, with the Fernleaf script or a test's own,
//! and the app's window on GPUI's test platform: no display, simulated clicks and keys, every frame
//! drawn.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

// One rule for every package that starts a daemon: see the file.
#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;

// Stand-in programs are written so that running one cannot fail as "Text file busy": see the file.
#[path = "../../../x100-sandbox/tests/common/program.rs"]
pub mod program;

// What a project is in when a test times out: see the file.
#[path = "../../../x100d/tests/common/dump.rs"]
mod dump;
// Not every test binary prints one.
#[allow(unused_imports)]
pub use dump::dump;
// Waiting on what a project does, not on a fixed time: the daemon's tests' own.
#[path = "../../../x100d/tests/common/until.rs"]
mod until;
#[allow(unused_imports)]
pub use until::{HUNG, until, until_while, working};

use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_client::{Client, Options};
use x100_core::action::AskMeAbout;
use x100_core::driver::DriverState;
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_core::settings::DaemonSetting;
use x100_core::time::Timestamp;
use x100_proto::{CreateProject, GetProject, SetDaemonSetting};

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const SEED: u64 = 7;
/// Bounds a hang; a whole run takes seconds.
pub const WAIT: Duration = Duration::from_secs(60);
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x100-orch/tests/scripts");

// A workspace binary beside the test executable, with a build-id check for x100d: see the file.
#[path = "../../../x100d/tests/common/binary.rs"]
mod binary_helper;
pub use binary_helper::binary;

pub struct Daemon {
    pub dir: tempfile::TempDir,
    scripts: PathBuf,
    env: Vec<(String, String)>,
    child: Option<Child>,
}

impl Daemon {
    /// A daemon that runs the Fernleaf script's harness, on a clock that moves only when told.
    pub fn fernleaf() -> Daemon {
        Daemon::fernleaf_with(&[])
    }

    /// The same, with `env` on top. Without it the daemon is pointed at `docker` and `gh`
    /// programs that do not exist, so it finds none of the builder's.
    pub fn fernleaf_with(env: &[(&str, String)]) -> Daemon {
        Daemon::start(None, env)
    }

    /// A daemon that runs `script`, a fake harness's script of the test's own, and otherwise as
    /// the Fernleaf one.
    pub fn scripted(script: &str) -> Daemon {
        Daemon::scripted_with(script, &[])
    }

    /// The same, with `env` on top.
    pub fn scripted_with(script: &str, env: &[(&str, String)]) -> Daemon {
        Daemon::start(Some(script), env)
    }

    fn start(script: Option<&str>, env: &[(&str, String)]) -> Daemon {
        // Under the build's own directory, not `/tmp`, which a sandbox replaces with its own.
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a temporary directory");
        let scripts = match script {
            Some(script) => {
                let scripts = dir.path().join("scripts");
                std::fs::create_dir_all(&scripts).expect("the scripts directory");
                std::fs::write(scripts.join("fake.toml"), script).expect("the script is written");
                scripts
            }
            None => PathBuf::from(SCRIPTS),
        };
        let env: Vec<(String, String)> =
            env.iter().map(|(k, v)| ((*k).into(), v.clone())).collect();
        let child = spawn(dir.path(), &scripts, START, &env);
        Daemon {
            dir,
            scripts,
            env,
            child: Some(child),
        }
    }

    /// Stops the daemon and starts it again on the same data, its fake clock at `at`, as after
    /// the builder's machine restarted.
    pub fn restart(&mut self, at: Timestamp) {
        self.stop();
        self.child = Some(spawn(self.dir.path(), &self.scripts, at, &self.env));
    }

    /// SIGKILL leaves driver processes behind; SIGTERM lets the daemon stop them.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status();
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.path().join("data/x100d.sock")
    }

    /// Where the daemon makes a project's code directory when its CEO sets it up.
    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn(dir: &Path, scripts: &Path, at: Timestamp, env: &[(String, String)]) -> Child {
    Command::new(binary("x100d"))
        .arg("--data-dir")
        .arg(dir.join("data"))
        // Code directories go under the test's own directory, never the builder's `~/x100`.
        .arg("--projects-root")
        .arg(dir.join("projects"))
        .arg("--scripts-dir")
        .arg(scripts)
        .arg("--fake-harness")
        .arg(binary("x100d-fake-harness"))
        .arg("--fake-clock")
        .arg(at.as_millis().to_string())
        // The same looks for the same team on every run.
        .arg("--seed")
        .arg(SEED.to_string())
        // The vault's key is a file in the test's data directory, never in a keychain.
        .env("X100_NO_KEYCHAIN", "1")
        .env("X100_DOCKER", "/nonexistent/x100-test/docker")
        .env("X100_GH", "/nonexistent/x100-test/gh")
        .env("X100_GLAB", "/nonexistent/x100-test/glab")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .spawn()
        .expect("x100d starts")
}

/// The daemon, a Tokio runtime for clients, and the app's GPUI test context.
pub struct Run {
    pub rt: tokio::runtime::Runtime,
    pub daemon: Daemon,
    pub cx: TestAppContext,
}

impl Run {
    pub fn start() -> Run {
        Run::start_with(&[])
    }

    /// A run whose daemon has `env` on top of the usual.
    pub fn start_with(env: &[(&str, String)]) -> Run {
        Run::with_daemon(Daemon::fernleaf_with(env))
    }

    /// A run whose daemon runs the test's own `script`.
    pub fn scripted(script: &str) -> Run {
        Run::with_daemon(Daemon::scripted(script))
    }

    /// The same, with `env` on top for its daemon.
    pub fn scripted_with(script: &str, env: &[(&str, String)]) -> Run {
        Run::with_daemon(Daemon::scripted_with(script, env))
    }

    fn with_daemon(daemon: Daemon) -> Run {
        let rt = tokio::runtime::Runtime::new().expect("a runtime");
        let cx = TestAppContext::single();
        cx.update(x100_app::init);
        Run { rt, daemon, cx }
    }

    /// Settings only needs a project with a name so the shell shows its tabs.
    pub fn settings_project() -> (Run, Client, ProjectId) {
        let run = Run::scripted(
            r#"
[harness]
name = "fake-settings"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#,
        );
        let client = run.client();
        let project = run.rt.block_on(async {
            let project = client
                .request(CreateProject {
                    source: x100_proto::ProjectSource::New {
                        name: "Settings".into(),
                    },
                    settings: None,
                })
                .await
                .expect("the project is created")
                .project;
            client
                .send_chat(project, "Configure the project.", vec![], None)
                .await
                .expect("the first message is sent");
            project
        });
        run.settle(&client, project);
        (run, client, project)
    }

    /// Adds a scale fixture with the daemon stopped, then starts it against the saved events.
    /// The UI still reads from the daemon while the fixture avoids an RPC and sync per row.
    pub fn seed_events(
        &mut self,
        project: ProjectId,
        at: Timestamp,
        events: Vec<(x100_core::party::Actor, x100_core::event::ProjectEvent)>,
    ) {
        self.daemon.stop();
        let data = self.daemon.dir.path().join("data");
        let dir = x100_store::project_dir(&data, project);
        let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(at));
        let store = x100_store::ProjectStore::open(&dir, clock).expect("the project store");
        store
            .log
            .append_all(events)
            .expect("the fixture events are stored");
        drop(store);
        self.daemon.restart(at);
    }

    pub fn client(&self) -> Client {
        let mut options = Options::new(self.daemon.socket(), "test");
        options.startup_timeout = WAIT;
        let client = self
            .rt
            .block_on(Client::connect(options))
            .expect("the daemon answers");
        // Where no sandbox can be made, drivers run without one so these tests can run at all.
        if !available::sandbox_works() {
            self.rt
                .block_on(client.request(SetDaemonSetting {
                    setting: DaemonSetting::RunWithoutSandbox(true),
                }))
                .expect("the setting is taken");
        }
        client
    }

    /// Waits long enough not to expire when the clock moves, as the daemon's Fernleaf test does.
    pub fn long_waits(&self, client: &Client) {
        self.rt
            .block_on(client.request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
            }))
            .expect("the setting is taken");
    }

    /// A new project for the Fernleaf script, made as the daemon's own Fernleaf test makes it:
    /// every agent on the script's short-lived model. Its first message is the test's to send.
    pub fn fernleaf_project(&self, client: &Client) -> ProjectId {
        self.long_waits(client);
        self.rt.block_on(async {
            let harness = client.with_state(|s| {
                s.daemon
                    .harnesses()
                    .find(|h| {
                        h.kind
                            == HarnessKind::Custom {
                                name: "fake-fernleaf".into(),
                            }
                    })
                    .map(|h| h.id)
                    .expect("the script's harness")
            });
            let settings = Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                after_merge: None,
                reflection: Default::default(),
                allowed: [harness].into(),
            };
            let project = client
                .request(CreateProject {
                    source: x100_proto::ProjectSource::New {
                        name: "Fernleaf".into(),
                    },
                    settings: Some(settings),
                })
                .await
                .expect("the project is created")
                .project;
            client
                .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
                .await
                .expect("the client holds it");
            project
        })
    }

    /// Waits until the client holds everything the daemon has written and nothing more happens
    /// without the builder or the clock, as the daemon's Fernleaf test does: for as long as a
    /// turn runs or an inbox holds something, however slow the machine.
    pub fn settle(&self, client: &Client, project: ProjectId) {
        self.rt.block_on(async {
            let after = client
                .request(GetProject { project })
                .await
                .expect("the project")
                .seq();
            until_while(
                client,
                project,
                "the run settles",
                |p| !quiet(p),
                |p| (p.seq() >= after && quiet(p)).then_some(()),
            )
            .await;
        });
    }

    /// Opens the window with notifications that go nowhere: a test never reaches the desktop.
    pub fn open(&mut self, client: Client) -> (WindowHandle<Shell>, VisualTestContext) {
        self.open_noting(client, std::sync::Arc::new(|_, _| {}))
    }

    pub fn open_noting(
        &mut self,
        client: Client,
        notifier: x100_app::session::Notifier,
    ) -> (WindowHandle<Shell>, VisualTestContext) {
        let window = self
            .cx
            .update(|cx| x100_app::open_window_with(cx, client, notifier))
            .expect("a window");
        let vcx = VisualTestContext::from_window(window.into(), &self.cx);
        (window, vcx)
    }
}

/// No turn running or starting, and nothing in any inbox waiting for one.
pub fn quiet(s: &ProjectState) -> bool {
    let busy = s.drivers().any(|d| {
        matches!(
            d.state,
            DriverState::Starting | DriverState::Running | DriverState::Compacting
        )
    });
    !busy && s.agents().all(|a| a.inbox.waiting().next().is_none())
}

/// Lets the app take in what the client has received: its tasks run on GPUI's test scheduler,
/// woken from the client's Tokio threads, so this runs them and gives those threads time.
pub fn pump(vcx: &mut VisualTestContext) {
    for _ in 0..10 {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    vcx.run_until_parked();
}

/// Pumps until `done` holds.
pub fn pump_until(
    vcx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let until = Instant::now() + WAIT;
    loop {
        pump(vcx);
        if done(vcx) {
            return;
        }
        assert!(Instant::now() < until, "timed out waiting until {what}");
    }
}

/// Pumps until the client's state gives a value: for what the app sends in several steps, each of
/// which runs only while the window's tasks are pumped.
pub fn pump_for<T>(
    vcx: &mut VisualTestContext,
    client: &Client,
    (what, within): (&str, Duration),
    f: impl Fn(&x100_proto::Snapshot) -> Option<T>,
) -> T {
    let until = Instant::now() + within;
    loop {
        pump(vcx);
        if let Some(found) = client.with_state(&f) {
            return found;
        }
        assert!(Instant::now() < until, "timed out waiting until {what}");
    }
}

pub fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector)
}

/// Clicks what is drawn as `selector`, first scrolling the page under the pointer, as the wheel
/// would, until its centre is inside the window: a part added above it must not leave it under
/// the fold.
pub fn new_from_picker(vcx: &mut VisualTestContext, name: &str) {
    pump_until(vcx, "project sources appear", |vcx| {
        bounds(vcx, "project-source-New project").is_some()
    });
    click(vcx, "project-source-New project");
    vcx.simulate_input(name);
    vcx.simulate_keystrokes("enter");
    pump_until(vcx, "the new project opens", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
}

pub fn selected_composer(
    window: WindowHandle<Shell>,
    vcx: &VisualTestContext,
) -> gpui::Entity<x100_app::chat::Composer> {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let project = shell.session().read(cx).selected().unwrap();
        shell
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .composer()
            .clone()
    })
}

pub fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let drawn = |vcx: &mut VisualTestContext| {
        vcx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector}"))
    };
    for _ in 0..30 {
        let y = drawn(vcx).center().y;
        let by = if y < gpui::px(0.) {
            200.
        } else if y > WINDOW_HEIGHT {
            -200.
        } else {
            break;
        };
        vcx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(gpui::px(900.), gpui::px(500.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by))),
            ..Default::default()
        });
        pump(vcx);
    }
    let b = drawn(vcx);
    vcx.simulate_click(b.center(), Modifiers::none());
    pump(vcx);
}

/// The app's window is 1400 by 900 pixels.
const WINDOW_HEIGHT: Pixels = gpui::px(900.);

/// The made-up host the fake provider is reached at through a daemon's proxy.
pub const FAKE_RESOLVE: &str = "provider.x100.test=127.0.0.1";

/// The fake provider's base URL by that host.
#[allow(dead_code)]
pub fn fake_base(provider: &x100_drivers::testing::FakeProvider) -> String {
    let port = provider
        .url()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    format!("http://provider.x100.test:{port}")
}
