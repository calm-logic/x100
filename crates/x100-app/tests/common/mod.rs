#![allow(dead_code)]
#[path = "../../../x100d/tests/common/runtime.rs"]
pub mod test_runtime;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;
pub mod helper;
pub mod open;

#[path = "../../../x100-sandbox/tests/common/program.rs"]
pub mod program;

#[path = "../../../x100d/tests/common/commit.rs"]
mod commit;
#[allow(unused_imports)]
pub use commit::{FERNLEAF_SPEC, code_dir, commit_files, git, review_every_part, seed_request};
#[path = "../../../x100d/tests/common/dump.rs"]
mod dump;
#[allow(unused_imports)]
pub use dump::dump;
#[path = "../../../x100d/tests/common/any_host.rs"]
pub mod any_host;
#[path = "../../../x100-client/tests/common/card_kinds.rs"]
pub mod card_kinds;
#[path = "../../../x100-client/tests/common/held_command.rs"]
mod held_command;
#[path = "../../../x100d/tests/common/until.rs"]
mod until;
#[allow(unused_imports)]
pub use until::{HUNG, until, until_while, working};

use gpui::{
    Bounds, InputEvent, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
};
use x100_app::shell::Shell;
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

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
pub const WAIT: Duration = Duration::from_secs(60);
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x100-orch/tests/scripts");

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
    pub fn fernleaf() -> Daemon {
        Daemon::fernleaf_with(&[])
    }

    pub fn fernleaf_with(env: &[(&str, String)]) -> Daemon {
        Daemon::start(None, env)
    }

    pub fn scripted(script: &str) -> Daemon {
        Daemon::scripted_with(script, &[])
    }

    pub fn scripted_with(script: &str, env: &[(&str, String)]) -> Daemon {
        Daemon::start(Some(&[("fake.toml", script)]), env)
    }

    fn start(scripts: Option<&[(&str, &str)]>, env: &[(&str, String)]) -> Daemon {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a temporary directory");
        let scripts = match scripts {
            Some(scripts) => {
                let dir = dir.path().join("scripts");
                std::fs::create_dir_all(&dir).expect("the scripts directory");
                for (file, script) in scripts {
                    std::fs::write(dir.join(file), script).expect("the script is written");
                }
                dir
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

    pub fn restart(&mut self, at: Timestamp) {
        self.stop();
        self.child = Some(spawn(self.dir.path(), &self.scripts, at, &self.env));
    }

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

    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    pub fn replace_script(&self, name: &str, script: &str) {
        std::fs::write(self.scripts.join(name), script).expect("the replacement script");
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
        .arg("--projects-root")
        .arg(dir.join("projects"))
        .arg("--scripts-dir")
        .arg(scripts)
        .arg("--fake-harness")
        .arg(binary("x100d-fake-harness"))
        .arg("--fake-clock")
        .arg(at.as_millis().to_string())
        .env("X100_NO_KEYCHAIN", "1")
        .envs(x100_core::testing::NO_INTEGRATIONS)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .spawn()
        .expect("x100d starts")
}

pub fn real_text() -> TestAppContext {
    #[cfg(target_os = "macos")]
    let text = std::sync::Arc::new(gpui_apple::AppleTextSystem::new());
    #[cfg(not(target_os = "macos"))]
    let text = gpui_platform::current_platform(true).text_system();
    let cx = TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text);
    cx.update(x100_app::init);
    cx
}

pub struct Run {
    pub rt: tokio::runtime::Runtime,
    pub daemon: Daemon,
    pub cx: TestAppContext,
}

impl Run {
    pub fn start() -> Run {
        Run::start_with(&[])
    }

    pub fn start_with(env: &[(&str, String)]) -> Run {
        Run::with_daemon(Daemon::fernleaf_with(env))
    }

    pub fn scripted(script: &str) -> Run {
        Run::with_daemon(Daemon::scripted(script))
    }

    pub fn scripted_many(scripts: &[(&str, &str)]) -> Run {
        Run::with_daemon(Daemon::start(Some(scripts), &[]))
    }

    pub fn scripted_with(script: &str, env: &[(&str, String)]) -> Run {
        Run::with_daemon(Daemon::scripted_with(script, env))
    }

    fn with_daemon(daemon: Daemon) -> Run {
        let rt = test_runtime::runtime();
        let cx = TestAppContext::single();
        cx.update(x100_app::init);
        Run { rt, daemon, cx }
    }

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

    pub fn seed_events(
        &mut self,
        project: ProjectId,
        at: Timestamp,
        events: Vec<(x100_core::party::Actor, x100_core::event::ProjectEvent)>,
    ) {
        self.while_stopped(at, |data| held_command::append(data, project, at, events));
    }

    pub fn seed_daemon_events(
        &mut self,
        at: Timestamp,
        events: impl IntoIterator<Item = x100_core::event::DaemonEvent>,
    ) {
        self.while_stopped(at, |data| {
            let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(at));
            let log = x100_store::open_daemon_log(data, clock).expect("the daemon's log");
            log.append_all(
                events
                    .into_iter()
                    .map(|event| (x100_core::party::Actor::Daemon, event))
                    .collect(),
            )
            .expect("the fixture event is stored");
        });
    }

    pub fn seed_thread(
        &mut self,
        project: ProjectId,
        at: Timestamp,
        items: Vec<x100_core::thread::NewThreadItem>,
    ) {
        self.while_stopped(at, |data| {
            let dir = x100_store::project_dir(data, project);
            let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(at));
            let store = x100_store::ProjectStore::open(&dir, clock).expect("the project store");
            for item in items {
                store.threads.upsert(item).expect("the row is stored");
            }
        });
    }

    fn while_stopped(&mut self, at: Timestamp, write: impl FnOnce(&Path)) {
        self.daemon.stop();
        write(&self.daemon.dir.path().join("data"));
        self.daemon.restart(at);
    }

    pub fn client(&self) -> Client {
        let mut options = Options::new(self.daemon.socket(), "test");
        options.startup_timeout = WAIT;
        let client = self
            .rt
            .block_on(Client::connect(options))
            .expect("the daemon answers");
        self.rt.block_on(any_host::on_any_host(&client));
        client
    }

    pub fn long_waits(&self, client: &Client) {
        self.rt
            .block_on(client.request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(Duration::from_secs(7 * 86_400)),
            }))
            .expect("the setting is taken");
    }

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
                code_mode: false,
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

pub const STACK_SCRIPT: &str = include_str!("../../../x100-client/tests/data/stack.toml");

pub struct Stacked {
    pub project: ProjectId,
    pub first: x100_core::id::ActionId,
    pub question: x100_core::id::MessageId,
    pub last: x100_core::id::ActionId,
}

impl Run {
    pub fn at(&self, client: &Client, at: Timestamp) {
        self.rt
            .block_on(client.request(x100_proto::SetClock { at }))
            .expect("the clock moves");
    }

    pub fn stacked(&self, client: &Client) -> Stacked {
        use x100_core::action::{Decision, Request};
        use x100_core::tool::ToolCall;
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
                client
                    .send_chat(
                        project,
                        "Launch Fernleaf\nA landing page for Fernleaf, a plant shop.",
                        vec![],
                        None,
                    )
                    .await?;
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
        self.at(client, START + Duration::from_secs(60));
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
        self.at(client, START + Duration::from_secs(120));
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
        client: &Client,
        project: ProjectId,
        lines: usize,
    ) -> x100_core::id::ActionId {
        let (lead, lease) = {
            let p = client.project(project).expect("the project");
            let lead = p.project().expect("created").lead;
            let lease = p.leases().next().expect("a connection was granted").lease;
            (lead, lease)
        };
        let id = x100_core::id::ActionId::from_u128(0x5eed);
        let events = held_command::command(lead, lease, id, held_command::numbered_lines(lines));
        self.seed_events(project, START, events);
        id
    }
}

const REVIEW_SCRIPT: &str = include_str!("../../screenshots/review.toml");

pub fn held_merge() -> (Run, Client, ProjectId, x100_core::id::TaskId) {
    held_merge_with(REVIEW_SCRIPT)
}

#[allow(dead_code)]
pub fn held_merge_of_two_pages() -> (Run, Client, ProjectId, x100_core::id::TaskId) {
    held_merge_with(&REVIEW_SCRIPT.replace(
        "{ run = \"printf",
        "{ run = \"seq 1 1900 > zy-numbers.txt; seq 1 1900 > zz-numbers.txt\" },\n  { run = \"printf",
    ))
}

fn held_merge_with(script: &str) -> (Run, Client, ProjectId, x100_core::id::TaskId) {
    let run = Run::scripted(script);
    let client = run.client();
    run.long_waits(&client);
    let (project, task) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        let question = client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                p.agent(p.project()?.lead)?.waits.values().next()?;
                p.open_questions().next().map(|q| q.message.id)
            })
            .await
            .expect("the project lead asks to be told to go");
        client
            .change_setting(
                project,
                x100_core::project::SettingChange::MergeReview(Some(true)),
            )
            .await
            .unwrap();
        let check = x100_core::review::CheckCommand {
            command: "true".into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
        };
        client
            .change_setting(
                project,
                x100_core::project::SettingChange::Check(Some(check)),
            )
            .await
            .unwrap();
        client
            .send_chat(project, "Go ahead", vec![], Some(question))
            .await
            .unwrap();
        let task = client
            .wait_for(WAIT * 4, |s| {
                let p = s.projects.get(&project)?;
                let task = p
                    .tasks()
                    .find(|t| t.task.title == "Write the page")?
                    .task
                    .id;
                p.held_actions()
                    .any(|a| matches!(a.action.request, x100_core::action::Request::Merge { task: t, .. } if t == Some(task)))
                    .then_some(task)
            })
            .await
            .expect("the worker's landing on main waits for review");
        (project, task)
    });
    run.settle(&client, project);
    (run, client, project, task)
}

pub fn questions_in_stack_order(p: &ProjectState) -> Vec<x100_client::questions::Card> {
    x100_client::stack::items(p, &Default::default())
        .into_iter()
        .filter_map(|i| i.question().cloned())
        .collect()
}

pub fn quiet(s: &ProjectState) -> bool {
    !s.is_settling() && s.agents().all(|a| a.inbox.waiting().next().is_none())
}

pub fn pump(vcx: &mut VisualTestContext) {
    for _ in 0..10 {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    vcx.run_until_parked();
}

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

pub fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector)
}

fn key_up(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
}

pub fn let_go(vcx: &mut VisualTestContext, key: &'static str) {
    key_up(vcx, key);
    vcx.executor().advance_clock(Duration::from_millis(60));
}

pub fn press(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    let_go(vcx, key);
    pump(vcx);
}

pub fn repeat_marked_as_held(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
}

pub fn keep_holding(vcx: &mut VisualTestContext, key: &'static str) {
    for _ in 0..2 {
        vcx.executor()
            .advance_clock(x100_app::dock::DECIDE_AFTER * 2);
        vcx.simulate_keystrokes(key);
        repeat_marked_as_held(vcx, key);
        key_up(vcx, key);
        vcx.executor().advance_clock(Duration::from_millis(40));
        vcx.simulate_keystrokes(key);
        pump(vcx);
        std::thread::sleep(Duration::from_millis(200));
        pump(vcx);
    }
}

pub fn new_from_picker(vcx: &mut VisualTestContext, name: &str) {
    pump_until(vcx, "project sources appear", |vcx| {
        bounds(vcx, "project-source-New project").is_some()
    });
    click(vcx, "project-source-New project");
    vcx.simulate_input(name);
    vcx.simulate_keystrokes("enter");
    pump_until(vcx, "the new project is loaded and open", |vcx| {
        if bounds(vcx, "project-picker").is_some() || bounds(vcx, "composer-input").is_none() {
            return false;
        }
        vcx.update(|window, cx| {
            let shell = window.root::<Shell>().flatten()?;
            let session = shell.read(cx).session().read(cx);
            let project = session.selected()?;
            session.project(project, |state, daemon| {
                daemon.project(project).is_some() && state.project().is_some()
            })
        }) == Some(true)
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

pub fn pump_until_drawn_scrolling_up(
    vcx: &mut VisualTestContext,
    list: &'static str,
    selector: &'static str,
) {
    pump_until(vcx, selector, |vcx| {
        let list = vcx
            .debug_bounds(list)
            .unwrap_or_else(|| panic!("{list} is drawn"));
        if vcx
            .debug_bounds(selector)
            .is_some_and(|b| list.contains(&b.center()))
        {
            return true;
        }
        vcx.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(200.))),
            ..Default::default()
        });
        false
    });
}

#[allow(dead_code)]
pub fn open_folds(vcx: &mut VisualTestContext, pane: &gpui::Entity<x100_app::agents::ThreadPane>) {
    pump(vcx);
    for _ in 0..50 {
        let closed = vcx.read(|cx| {
            let t = pane.read(cx);
            t.items_shown(cx)
                .into_iter()
                .zip(t.item_keys())
                .find(|(s, _)| s.kind == "fold" && s.open.is_empty())
                .map(|(_, key)| key)
        });
        let Some(key) = closed else { return };
        vcx.update(|_, cx| pane.update(cx, |t, cx| t.toggle(&key, cx)));
        pump(vcx);
    }
    panic!("the thread's folds did not open");
}

#[allow(dead_code)]
pub fn icon_with_tip(vcx: &mut VisualTestContext, selector: &'static str, tip: &str) {
    let icon = bounds(vcx, selector).unwrap_or_else(|| panic!("nothing drawn as {selector}"));
    assert_eq!(icon.size.width, icon.size.height, "{selector} is square");
    let sidebar_size = match selector {
        "daemon-settings-open" => Some(32.),
        "new-project" => Some(28.),
        _ if selector.starts_with("new-conversation-") => Some(24.),
        _ => None,
    };
    assert!(
        match sidebar_size {
            Some(size) => (icon.size.width - x100_app::zoom::px(size)).abs() <= gpui::px(1.),
            None => icon.size.width <= x100_app::zoom::px(28.) + gpui::px(0.5),
        },
        "{selector} is small: {icon:?}"
    );
    vcx.simulate_mouse_move(icon.center(), None, Modifiers::none());
    vcx.executor().advance_clock(Duration::from_millis(400));
    pump(vcx);
    let shown = leak(format!("hover-tip: {tip}"));
    assert!(
        bounds(vcx, shown).is_some(),
        "hovering {selector} shows {tip:?}"
    );
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(1.), gpui::px(1.)),
        None,
        Modifiers::none(),
    );
    pump(vcx);
}

pub fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    if vcx.debug_bounds(selector).is_none() {
        pump_until(vcx, &format!("{selector} is drawn"), |vcx| {
            vcx.debug_bounds(selector).is_some()
        });
    }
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
    click_at(vcx, b.center());
    pump(vcx);
}

pub fn click_at(vcx: &mut VisualTestContext, position: Point<Pixels>) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::none());
    let down = MouseDownEvent {
        position,
        modifiers,
        button,
        click_count: 1,
        first_mouse: false,
    };
    let up = MouseUpEvent {
        position,
        modifiers,
        button,
        click_count: 1,
    };
    vcx.update(|window, cx| {
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    });
    vcx.run_until_parked();
}

const WINDOW_HEIGHT: Pixels = gpui::px(900.);

pub const FAKE_RESOLVE: &str = "provider.x100.test=127.0.0.1";

#[allow(dead_code)]
pub fn fake_base(provider: &x100_harness::testing::FakeProvider) -> String {
    let port = provider
        .url()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    format!("http://provider.x100.test:{port}")
}

pub fn cards(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
) -> Vec<x100_app::agents::CardShown> {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let Some(views) = shell.project(project) else {
            return Vec::new();
        };
        views
            .chat
            .read(cx)
            .thread()
            .map(|pane| pane.read(cx).cards(cx))
            .unwrap_or_default()
    })
}

pub fn drawn_card(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
    what: &str,
    is: impl Fn(&x100_app::agents::CardShown) -> bool,
) -> x100_app::agents::CardShown {
    let mut found = None;
    pump_until(vcx, what, |vcx| {
        found = cards(window, vcx, project)
            .into_iter()
            .find(|c| is(c) && bounds(vcx, leak(c.selector())).is_some());
        found.is_some()
    });
    found.unwrap()
}
