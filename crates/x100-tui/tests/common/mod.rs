#![allow(dead_code)]
#[path = "../../../x100d/tests/common/runtime.rs"]
pub mod test_runtime;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;

#[path = "../../../x100-sandbox/tests/common/program.rs"]
pub mod program;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use x100_client::{Client, Options};
use x100_core::action::AskMeAbout;
use x100_core::action::{Decision, Request};
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_core::settings::DaemonSetting;
use x100_core::time::{FakeClock, Timestamp};
use x100_core::tool::ToolCall;
use x100_proto::{CreateProject, GetProject, SetDaemonSetting};
use x100_tui::remember::Remember;
use x100_tui::run::Tui;

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const WAIT: Duration = Duration::from_secs(60);
pub const BRIEF: &str =
    "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x100-orch/tests/scripts");

#[path = "../../../x100d/tests/common/binary.rs"]
mod binary_helper;
pub use binary_helper::binary;

#[path = "../../../x100d/tests/common/commit.rs"]
mod commit;
#[allow(unused_imports)]
pub use commit::{FERNLEAF_SPEC, code_dir, commit_files, seed_request};
#[path = "../../../x100-client/tests/common/card_kinds.rs"]
pub mod card_kinds;
#[path = "../../../x100d/tests/common/dump.rs"]
mod dump;
#[path = "../../../x100-client/tests/common/held_command.rs"]
mod held_command;
pub use dump::dump;

pub struct Daemon {
    pub dir: tempfile::TempDir,
    child: Option<Child>,
    scripts: PathBuf,
    env: Vec<(String, String)>,
}

impl Daemon {
    pub fn crash(&self, lease: x100_core::run::Lease) {
        let text = std::fs::read_to_string(self.dir.path().join("data/connections.json")).unwrap();
        let map: serde_json::Value = serde_json::from_str(&text).unwrap();
        let entries = map[lease.to_string()]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(!entries.is_empty(), "{lease} has a process on record");
        for e in entries {
            let group = format!("-{}", e["pid"].as_u64().unwrap());
            let killed = Command::new("kill")
                .args(["-KILL", "--", &group])
                .status()
                .unwrap();
            assert!(killed.success(), "kill {group}");
        }
    }

    pub fn fernleaf() -> Daemon {
        Daemon::start(None, &[])
    }

    pub fn scripted(script: &str, env: &[(&str, String)]) -> Daemon {
        Daemon::start(Some(script), env)
    }

    fn start(script: Option<&str>, env: &[(&str, String)]) -> Daemon {
        let dir = tempfile::tempdir().expect("a temporary directory");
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
            .arg("--projects-root")
            .arg(dir.join("projects"))
            .arg("--scripts-dir")
            .arg(scripts)
            .arg("--fake-harness")
            .arg(binary("x100d-fake-harness"))
            .arg("--fake-clock")
            .arg(START.as_millis().to_string())
            .env("X100_NO_KEYCHAIN", "1")
            .envs(x100_core::testing::NO_INTEGRATIONS)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .spawn()
            .expect("x100d starts")
    }

    pub fn stop_now(&mut self) {
        self.stop();
    }

    pub fn start_again(&mut self) {
        assert!(self.child.is_none(), "the daemon was stopped first");
        self.child = Some(Daemon::spawn(self.dir.path(), &self.scripts, &self.env));
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.path().join("data/x100d.sock")
    }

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
        let rt = test_runtime::runtime();
        let mut options = Options::new(daemon.socket(), "test");
        options.startup_timeout = WAIT;
        let client = rt
            .block_on(Client::connect(options))
            .expect("the daemon answers");
        if !available::sandbox_works() {
            rt.block_on(client.request(SetDaemonSetting {
                setting: DaemonSetting::RunWithoutSandbox(true),
            }))
            .expect("the setting is taken");
        }
        for setting in [
            DaemonSetting::MemoryFloor(x100_core::capacity::ByteCount(0)),
            DaemonSetting::DiskFloor(x100_core::capacity::ByteCount(0)),
        ] {
            rt.block_on(client.request(SetDaemonSetting { setting }))
                .expect("the setting is taken");
        }
        Run { rt, daemon, client }
    }

    pub fn long_waits(&self) {
        self.rt
            .block_on(self.client.request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
            }))
            .expect("the setting is taken");
    }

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
                effort: x100_core::effort::EffortRange::FULL,
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                after_merge: None,
                pipeline: Vec::new(),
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
            let dir = code_dir(client, project).await;
            commit_files(&dir, &[("specs/brief.md", FERNLEAF_SPEC)], "The brief");
            project
        })
    }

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

    pub fn tui(&self, remember: Remember) -> Screen {
        self.tui_sized(remember, 200, 60)
    }

    pub fn tui_sized(&self, remember: Remember, width: u16, height: u16) -> Screen {
        screen_on(&self.client, self.rt.handle(), remember, width, height)
    }

    pub fn stacked(&self) -> Stacked {
        let client = &self.client;
        let project = self
            .rt
            .block_on(async {
                let project = client
                    .request(CreateProject {
                        source: x100_proto::ProjectSource::New {
                            name: "Fernleaf".into(),
                        },
                        settings: None,
                    })
                    .await?
                    .project;
                client
                    .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
                    .await?;
                client
                    .request(x100_proto::ChangeProjectSetting {
                        project,
                        change: x100_core::project::SettingChange::AskMeAbout(
                            AskMeAbout::EveryDecision,
                        ),
                    })
                    .await?;
                client.send_chat(project, BRIEF, vec![], None).await?;
                Ok::<_, x100_client::ClientError>(project)
            })
            .expect("the project is created");
        let (plain, asking) = self
            .rt
            .block_on(client.wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let held = |of: fn(&ToolCall) -> bool| {
                    p.held_actions()
                        .find(
                            |a| matches!(&a.action.request, Request::Tool { call, .. } if of(call)),
                        )
                        .map(|a| a.action.id)
                };
                Some((
                    held(|c| matches!(c, ToolCall::Schedule { .. }))?,
                    held(|c| matches!(c, ToolCall::Ask { .. }))?,
                ))
            }))
            .expect("a job and a question are held");
        self.at(START + Duration::from_secs(60));
        self.rt
            .block_on(client.decide_action(project, asking, Decision::Approved))
            .expect("the question is let through");
        let question = self
            .rt
            .block_on(client.wait_for(WAIT, |s| {
                s.projects
                    .get(&project)?
                    .open_questions()
                    .next()
                    .map(|m| m.message.id)
            }))
            .expect("the question is asked");
        self.at(START + Duration::from_secs(120));
        self.rt
            .block_on(client.send_chat(project, "Second round", vec![], None))
            .expect("the second message is sent");
        let last = self
            .rt
            .block_on(client.wait_for(WAIT, |s| {
                s.projects
                    .get(&project)?
                    .held_actions()
                    .find(|a| {
                        matches!(
                            &a.action.request,
                            Request::Tool {
                                call: ToolCall::Schedule { does: x100_core::tool::JobRequest::Wake { note, .. }, .. },
                                ..
                            } if note.contains("specs/brief.md#launch")
                        )
                    })
                    .map(|a| a.action.id)
            }))
            .expect("the job that links the brief is held");
        Stacked {
            project,
            first: plain,
            question,
            last,
        }
    }

    pub fn holding_a_command(
        &mut self,
        project: ProjectId,
        lines: usize,
    ) -> x100_core::id::ActionId {
        let (lead, lease) = {
            let p = self.client.project(project).expect("the project");
            let lead = p.project().expect("created").lead;
            let lease = p.leases().next().expect("a connection was granted").lease;
            (lead, lease)
        };
        let id = x100_core::id::ActionId::from_u128(0x5eed);
        let events = held_command::command(lead, lease, id, held_command::numbered_lines(lines));
        self.daemon.stop_now();
        let data = self.daemon.dir.path().join("data");
        held_command::append(&data, project, START, events);
        self.daemon.start_again();
        let mut options = Options::new(self.daemon.socket(), "test");
        options.startup_timeout = WAIT;
        self.client = self
            .rt
            .block_on(Client::connect(options))
            .expect("the daemon answers");
        id
    }

    pub fn at(&self, at: Timestamp) {
        self.rt
            .block_on(self.client.request(x100_proto::SetClock { at }))
            .expect("the clock moves");
    }
}

pub struct Stacked {
    pub project: ProjectId,
    pub first: x100_core::id::ActionId,
    pub question: x100_core::id::MessageId,
    pub last: x100_core::id::ActionId,
}

pub const STACK_SCRIPT: &str = include_str!("../../../x100-client/tests/data/stack.toml");

pub fn quiet(s: &ProjectState) -> bool {
    !s.is_settling() && s.agents().all(|a| a.inbox.waiting().next().is_none())
}

pub fn screen_on(
    client: &Client,
    handle: &tokio::runtime::Handle,
    remember: Remember,
    width: u16,
    height: u16,
) -> Screen {
    let mut tui = Tui::new(client.clone(), handle.clone(), remember);
    let clock = FakeClock::new(START);
    tui.app.clock = std::sync::Arc::new(clock.clone());
    Screen {
        tui,
        clock,
        terminal: Terminal::new(TestBackend::new(width, height)).expect("a test terminal"),
    }
}

pub fn capture(name: &str, text: &str) {
    if let Some(dir) = std::env::var_os("X100_SCREENS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text: Vec<&str> = text.lines().map(str::trim_end).collect();
        std::fs::write(dir.join(format!("{name}.txt")), text.join("\n") + "\n").unwrap();
    }
}

pub struct Screen {
    pub tui: Tui,
    pub clock: FakeClock,
    terminal: Terminal<TestBackend>,
}

impl Screen {
    pub fn buffer(&mut self) -> ratatui::buffer::Buffer {
        self.tui.drain();
        self.terminal.draw(|f| self.tui.app.draw(f)).expect("draws");
        self.terminal.backend().buffer().clone()
    }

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
        let said = text.to_lowercase();
        assert!(
            !said.contains(x100_core::testing::RETIRED_TITLE),
            "the screen says the retired title:\n{text}"
        );
        text
    }

    pub fn press(&mut self, key: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        self.tui.app.key(KeyEvent::new(key, KeyModifiers::NONE));
    }

    pub fn alt(&mut self, key: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        self.tui.app.key(KeyEvent::new(key, KeyModifiers::ALT));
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

    #[allow(dead_code)]
    pub fn wait_open(&mut self, what: &str, mut done: impl FnMut(&str) -> bool) -> String {
        let until = Instant::now() + WAIT;
        loop {
            std::thread::sleep(Duration::from_millis(5));
            open_folds(self);
            let text = self.text();
            if done(&text) {
                return text;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting until {what} with every fold open; the screen shows\n{text}"
            );
        }
    }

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

pub fn footer(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

#[allow(dead_code)]
pub fn open_folds(screen: &mut Screen) {
    use x100_tui::page::Target;
    for _ in 0..50 {
        screen.text();
        let width = screen.tui.app.body.0 as usize;
        let page = screen.tui.app.page(width).expect("a project is open");
        let closed = page.targets().into_iter().find_map(|(i, t)| match t {
            Target::Toggle(keys)
                if page.items[i]
                    .line
                    .spans
                    .last()
                    .is_some_and(|s| s.content.ends_with('▾')) =>
            {
                Some(keys.clone())
            }
            _ => None,
        });
        let Some(keys) = closed else {
            return;
        };
        let ui = screen.tui.app.project_ui_mut().expect("a project is open");
        for thread in ui.threads_mut() {
            for key in &keys {
                thread.toggle(key);
            }
        }
    }
    panic!("the thread's folds did not open");
}

pub fn select_card(screen: &mut Screen, label: &str) -> x100_core::fold::Waiting {
    let is = |t: &x100_tui::page::Target| matches!(t, x100_tui::page::Target::Card(w) if x100_client::waiting::label(w) == label);
    let until = std::time::Instant::now() + WAIT;
    loop {
        screen.text();
        let selected = screen.tui.app.selected();
        if let Some(x100_tui::page::Target::Card(w)) = selected.as_ref().filter(|t| is(t)) {
            return *w.clone();
        }
        let width = screen.tui.app.body.0 as usize;
        let page = screen.tui.app.page(width).expect("a project is open");
        let targets: Vec<&x100_tui::page::Target> =
            page.targets().into_iter().map(|(_, t)| t).collect();
        let want = targets.iter().position(|t| is(t));
        let at = targets.iter().position(|t| Some(*t) == selected.as_ref());
        assert!(
            std::time::Instant::now() < until && want.is_some(),
            "no open {label} card to select:\n{}",
            page.plain()
        );
        let (want, at) = (want.unwrap(), at.unwrap_or(0));
        for _ in at..want {
            screen.press(ratatui::crossterm::event::KeyCode::Down);
        }
        for _ in want..at {
            screen.press(ratatui::crossterm::event::KeyCode::Up);
        }
    }
}
