//! Manual reflection runs beside project work.

mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::notice::Outcome;
use x100_app::settings::{Reflected, ReflectionPart, SettingsView};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_client::Client;
use x100_core::driver::DriverState;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::settings::DaemonSetting;
use x100_core::task::TaskState;
use x100_proto::{CreateProject, SetDaemonSetting};

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "\nHOLD" }
repeat = true
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\n## Request\nHold the line." } } },
  { call = { raise_task = { title = "HOLD", ask = "Hold the line.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look again." } } } }, save = "later" },
  { call = { update_task = { task = "{{requested.task}}", progress = { note = "Holding.", done = 10 } } }, save = "hold" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Holding.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Reflect on the last piece of work" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Nothing to try." } } },
  { call = { wait = { task = "{{hold.task}}", progress = { note = "Holding.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

impl Open {
    /// A project on a folder of its own whose CEO was sent `first`, once the project is quiet, and
    /// the window open on it.
    fn start(first: &str, done: impl Fn(&ProjectState) -> bool) -> Open {
        let mut run = Run::scripted(SCRIPT);
        let client = run.client();
        let dir = run.daemon.dir.path().join("reflection");
        std::fs::create_dir_all(&dir).expect("the project's folder");
        let project = run.rt.block_on(async {
            // A turn that makes no progress gives its task up at once, as in the daemon's test.
            client
                .request(SetDaemonSetting {
                    setting: DaemonSetting::TurnsWithoutProgress(1),
                })
                .await
                .expect("the setting is taken");
            let project = client
                .request(CreateProject {
                    source: x100_proto::ProjectSource::Local {
                        path: dir.to_string_lossy().into_owned(),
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
            client
                .send_chat(project, first, vec![], None)
                .await
                .expect("the first message is sent");
            project
        });
        let ceo = client.project(project).unwrap().project().unwrap().ceo;
        run.rt
            .block_on(client.wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                done(p).then_some(())
            }))
            .expect("the CEO has done what it was sent");
        idle(&run, &client, project, ceo);
        let (window, mut vcx) = run.open(client.clone());
        pump_until(&mut vcx, "the main panel opens", |vcx| {
            bounds(vcx, "tab-Settings").is_some()
        });
        Open {
            run,
            client,
            project,
            window,
            vcx,
        }
    }

    fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    fn main(&self) -> Entity<MainPanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        })
    }

    /// Opens Settings and returns its Reflection part.
    fn reflection_part(&mut self) -> Entity<ReflectionPart> {
        click(&mut self.vcx, "tab-Settings");
        let main = self.main();
        let settings: Entity<SettingsView> = self
            .vcx
            .read(|cx| main.read(cx).tab_view(Tab::Settings))
            .expect("the Settings tab");
        self.vcx.read(|cx| settings.read(cx).reflection().clone())
    }

    /// Clicks Reflect now and waits for what came back.
    fn reflect_now(&mut self, part: &Entity<ReflectionPart>) -> Reflected {
        click(&mut self.vcx, "reflect-now");
        let mut said = None;
        pump_until(&mut self.vcx, "Reflect now says what came back", |vcx| {
            said = vcx.read(|cx| part.read(cx).reflected().cloned());
            !matches!(said, None | Some(Reflected::Said(Outcome::Working)))
        });
        said.unwrap()
    }
}

/// Waits until the CEO has nothing waiting and no turn is running.
fn idle(run: &Run, client: &Client, project: ProjectId, ceo: AgentId) {
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let busy = p.drivers().any(|d| d.state == DriverState::Running);
            (p.agent(ceo)?.inbox.is_empty() && !busy).then_some(())
        }))
        .expect("the project goes quiet");
}

#[test]
fn reflect_now_runs_beside_the_builders_task() {
    let held = |p: &ProjectState| {
        p.tasks()
            .any(|t| t.task.title == "HOLD" && matches!(t.state, TaskState::InProgress(..)))
            && p.agents().any(|a| !a.waits.is_empty())
    };
    let mut o = Open::start("HOLD", held);
    let part = o.reflection_part();
    let before = o.state().tasks().count();

    // The chief is on the builder's task, and a reflection opens beside it, the builder's task
    // still the chief's. That a second waits for the first is the orchestrator's test
    // `a_reflection_starts_only_with_a_signal_since_the_last_and_one_at_a_time`, since this
    // script's chief reports a reflection at once.
    let Reflected::Opened(first) = o.reflect_now(&part) else {
        panic!("Reflect now was refused beside the builder's task");
    };
    let s = o.state();
    assert_eq!(s.tasks().count(), before + 1);
    assert!(s.reflection_of(first).is_some());
    assert!(
        s.tasks()
            .any(|t| t.task.title == "HOLD" && matches!(t.state, TaskState::InProgress(..))),
        "the builder's task is still the chief's"
    );
    // Once the reflection has run its turn, the builder's task is still the chief's.
    o.run
        .rt
        .block_on(o.client.wait_for(WAIT, |st| {
            let p = st.projects.get(&o.project)?;
            p.task(first)
                .is_some_and(|t| !matches!(t.state, TaskState::InProgress(..)))
                .then_some(())
        }))
        .expect("the reflection reports");
    assert!(
        o.state()
            .tasks()
            .any(|t| t.task.title == "HOLD" && matches!(t.state, TaskState::InProgress(..))),
        "the builder's task is still the chief's once the reflection reported"
    );
}
