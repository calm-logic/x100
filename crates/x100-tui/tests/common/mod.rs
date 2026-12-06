//! A real `x100d` as a child process on the fake clock, running the Fernleaf script, and helpers to
//! read what the interface shows.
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

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use x100_client::{Client, Options};
use x100_core::action::AskMeAbout;
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_core::settings::DaemonSetting;
use x100_core::time::Timestamp;
use x100_proto::{CreateProject, GetProject, SetDaemonSetting};
use x100_tui::remember::Remember;
use x100_tui::run::Tui;

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const SEED: u64 = 7;
/// Bounds a hang; a whole run takes seconds.
pub const WAIT: Duration = Duration::from_secs(60);
const DEFERRED_WIRE_KEYS: [&str; 1] = ["chief_and_leads_below"];
const SKILL_SENTENCES_OF_K2: [&str; 2] = [
    "how the chief writes to the builder.",
    "anything else the chief writes.",
];
pub const BRIEF: &str =
    "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x100-orch/tests/scripts");

// A workspace binary beside the test executable, with a build-id check for x100d: see the file.
#[path = "../../../x100d/tests/common/binary.rs"]
mod binary_helper;
pub use binary_helper::binary;

#[path = "../../../x100d/tests/common/dump.rs"]
mod dump;
pub use dump::dump;

pub struct Daemon {
    pub dir: tempfile::TempDir,
    child: Option<Child>,
    /// What it was started with, to start it again the same way.
    scripts: PathBuf,
    env: Vec<(String, String)>,
}

impl Daemon {
    /// A daemon that runs the Fernleaf script's harness, on a clock that moves only when told.
    pub fn fernleaf() -> Daemon {
        Daemon::start(None, &[])
    }

    /// A daemon that runs `script`, a fake harness's script of the test's own, with `env` on top
    /// of the usual. Without it the daemon is pointed at `docker` and `gh` programs that do not
    /// exist, so it finds none of the builder's.
    pub fn scripted(script: &str, env: &[(&str, String)]) -> Daemon {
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
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        let child = Daemon::spawn(dir.path(), &scripts, &env);
        Daemon {
            dir,
            child: Some(child),
            scripts,
            env,
        }
    }

    fn spawn(dir: &Path, scripts: &Path, env: &[(String, String)]) -> Child {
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
            .arg(START.as_millis().to_string())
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

    /// Stops it as the builder does, and waits until it has.
    pub fn stop_now(&mut self) {
        self.stop();
    }

    /// The same build started again on the same data, once it has stopped.
    pub fn start_again(&mut self) {
        assert!(self.child.is_none(), "the daemon was stopped first");
        self.child = Some(Daemon::spawn(self.dir.path(), &self.scripts, &self.env));
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.path().join("data/x100d.sock")
    }

    /// SIGTERM lets the daemon stop its drivers; SIGKILL would leave them behind.
    fn stop(&mut self) {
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
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The daemon, a Tokio runtime for the client, and a client on it.
pub struct Run {
    pub rt: tokio::runtime::Runtime,
    pub daemon: Daemon,
    pub client: Client,
}

impl Run {
    pub fn start() -> Run {
        Run::with(Daemon::fernleaf())
    }

    pub fn scripted(script: &str, env: &[(&str, String)]) -> Run {
        Run::with(Daemon::scripted(script, env))
    }

    fn with(daemon: Daemon) -> Run {
        let rt = tokio::runtime::Runtime::new().expect("a runtime");
        let mut options = Options::new(daemon.socket(), "test");
        options.startup_timeout = WAIT;
        let client = rt
            .block_on(Client::connect(options))
            .expect("the daemon answers");
        // Where no sandbox can be made, drivers run without one so these tests can run at all.
        if !available::sandbox_works() {
            rt.block_on(client.request(SetDaemonSetting {
                setting: DaemonSetting::RunWithoutSandbox(true),
            }))
            .expect("the setting is taken");
        }
        Run { rt, daemon, client }
    }

    /// Waits long enough not to expire when the clock moves, as the daemon's Fernleaf test does.
    pub fn long_waits(&self) {
        self.rt
            .block_on(self.client.request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
            }))
            .expect("the setting is taken");
    }

    /// A new project for the Fernleaf script, every agent on the script's short-lived model. Its
    /// first message is the test's to send.
    pub fn fernleaf_project(&self) -> ProjectId {
        self.long_waits();
        let client = &self.client;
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
    /// without the builder or the clock.
    pub fn settle(&self, project: ProjectId) {
        let client = &self.client;
        self.rt.block_on(async {
            let after = client
                .request(GetProject { project })
                .await
                .expect("the project")
                .seq();
            let deadline = Instant::now() + Duration::from_secs(600);
            let mut seen = None;
            loop {
                // Work can take longer under parallel test load. Still bound stalls between
                // project events and cap the total so endless activity fails as well.
                let timeout = WAIT.min(deadline.saturating_duration_since(Instant::now()));
                let (seq, settled) = client
                    .wait_for(timeout, |s| {
                        let p = s.projects.get(&project)?;
                        let seq = p.seq();
                        let settled = seq >= after && quiet(p);
                        (settled || seq > seen).then_some((seq, settled))
                    })
                    .await
                    .unwrap_or_else(|_| panic!("the run never settled\n{}", dump(client, project)));
                if settled {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the run never settled\n{}",
                    dump(client, project)
                );
                seen = seq;
            }
        });
    }

    /// The client's copy of `project` once it holds everything the daemon had written when asked.
    /// A request's answer, or another client's, can arrive before the events that record what was
    /// done: the protocol orders a connection's answers and its notifications in no way.
    pub fn caught_up(&self, project: ProjectId) -> ProjectState {
        let client = &self.client;
        self.rt.block_on(async {
            let written = client
                .request(GetProject { project })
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
        })
    }

    /// An interface on this run's client, as the full screen is, without a terminal.
    pub fn tui(&self, remember: Remember) -> Screen {
        self.tui_sized(remember, 200, 60)
    }

    /// The same, on a terminal of `width` columns and `height` rows.
    pub fn tui_sized(&self, remember: Remember, width: u16, height: u16) -> Screen {
        let tui = Tui::new(self.client.clone(), self.rt.handle().clone(), remember);
        Screen {
            tui,
            terminal: Terminal::new(TestBackend::new(width, height)).expect("a test terminal"),
        }
    }
}

/// No turn running or starting, and nothing in any inbox waiting for one.
pub fn quiet(s: &ProjectState) -> bool {
    use x100_core::driver::DriverState;
    let busy = s.drivers().any(|d| {
        matches!(
            d.state,
            DriverState::Starting | DriverState::Running | DriverState::Compacting
        )
    });
    !busy && s.agents().all(|a| a.inbox.waiting().next().is_none())
}

/// An interface on `client`, drawn on a test terminal of `width` columns and `height` rows, for a
/// test whose daemon is not the real one.
pub fn screen_on(
    client: &Client,
    handle: &tokio::runtime::Handle,
    remember: Remember,
    width: u16,
    height: u16,
) -> Screen {
    let tui = Tui::new(client.clone(), handle.clone(), remember);
    Screen {
        tui,
        terminal: Terminal::new(TestBackend::new(width, height)).expect("a test terminal"),
    }
}

/// Saves what a screen showed as `name.txt` in the folder `X100_SCREENS` names, if the run names one.
/// Cells the interface cleared are blanks to the terminal; the saved text has none at ends.
pub fn capture(name: &str, text: &str) {
    if let Some(dir) = std::env::var_os("X100_SCREENS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text: Vec<&str> = text.lines().map(str::trim_end).collect();
        std::fs::write(dir.join(format!("{name}.txt")), text.join("\n") + "\n").unwrap();
    }
}

/// The interface and a terminal it draws on.
pub struct Screen {
    pub tui: Tui,
    terminal: Terminal<TestBackend>,
}

impl Screen {
    /// What the screen shows now, each cell with its style.
    pub fn buffer(&mut self) -> ratatui::buffer::Buffer {
        self.tui.drain();
        self.terminal.draw(|f| self.tui.app.draw(f)).expect("draws");
        self.terminal.backend().buffer().clone()
    }

    /// What the screen shows now, one string per row with trailing blanks cut.
    pub fn text(&mut self) -> String {
        let buffer = self.buffer();
        let width = buffer.area.width as usize;
        let text = buffer
            .content()
            .chunks(width)
            .map(|row| {
                row.iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut said = text.to_lowercase().replace(DEFERRED_WIRE_KEYS[0], "");
        for sentence in SKILL_SENTENCES_OF_K2 {
            said = said.replace(sentence, "");
        }
        assert!(!said.contains("chief"), "the screen says chief:\n{text}");
        text
    }

    pub fn press(&mut self, key: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        self.tui.app.key(KeyEvent::new(key, KeyModifiers::NONE));
    }

    pub fn ctrl(&mut self, c: char) {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        self.tui
            .app
            .key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.press(ratatui::crossterm::event::KeyCode::Char(c));
        }
    }

    /// Moves the selection to the line that stands for `target`, from the top, and says whether
    /// it is listed.
    pub fn select(&mut self, target: &x100_tui::page::Target) -> bool {
        use ratatui::crossterm::event::KeyCode;
        self.text();
        self.press(KeyCode::Home);
        for _ in 0..80 {
            if self.tui.app.selected().as_ref() == Some(target) {
                return true;
            }
            self.press(KeyCode::Down);
        }
        false
    }

    /// Redraws until `done` holds for the screen, applying what arrives meanwhile.
    pub fn wait_for(&mut self, what: &str, mut done: impl FnMut(&str) -> bool) -> String {
        let until = Instant::now() + WAIT;
        loop {
            std::thread::sleep(Duration::from_millis(5));
            let text = self.text();
            if done(&text) {
                return text;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting until {what}; the screen shows\n{text}"
            );
        }
    }
}
