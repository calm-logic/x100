mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::notice::Outcome;
use x100_app::settings::{Reflected, ReflectionPart, SettingsView};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::run::LeaseState;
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
  { call = { task = { raise = { title = "HOLD", ask = "Hold the line.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look again." } } } }, save = "later" },
  { call = { task = { update = { task = "{{requested.task}}", progress = { note = "Holding.", done = 10 } } } }, save = "hold" },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Holding.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nCARRY ON" }
steps = [
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Holding.", done = 10 } } } },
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

type Step<'a> = (&'a str, fn(&ProjectState) -> bool);

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

impl Open {
    fn start(steps: &[Step]) -> Open {
        let mut run = Run::scripted(SCRIPT);
        let client = run.client();
        let dir = run.daemon.dir.path().join("reflection");
        std::fs::create_dir_all(&dir).expect("the project's folder");
        let project = run.rt.block_on(async {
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
                        name: None,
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
            for &(message, done) in steps {
                client
                    .send_chat(project, message, vec![], None)
                    .await
                    .expect("the message is sent");
                client
                    .wait_for(WAIT, |s| {
                        let p = s.projects.get(&project)?;
                        done(p).then_some(())
                    })
                    .await
                    .expect("the project lead has done what it was sent");
            }
            project
        });
        let lead = client.project(project).unwrap().project().unwrap().lead;
        idle(&run, &client, project, lead);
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

    fn reflection_part(&mut self) -> Entity<ReflectionPart> {
        click(&mut self.vcx, "tab-Settings");
        let main = self.main();
        let settings: Entity<SettingsView> = self
            .vcx
            .read(|cx| main.read(cx).tab_view(Tab::Settings))
            .expect("the Settings tab");
        self.vcx.read(|cx| settings.read(cx).reflection().clone())
    }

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

fn idle(run: &Run, client: &Client, project: ProjectId, lead: AgentId) {
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let busy = p.leases().any(|d| d.state == LeaseState::Running);
            (p.agent(lead)?.inbox.is_empty() && !busy).then_some(())
        }))
        .expect("the project goes quiet");
}

fn hold(p: &ProjectState) -> Option<&TaskState> {
    let lead = p.project()?.lead;
    p.tasks()
        .find(|t| t.task.title == "HOLD")
        .map(|t| &t.state)
        .filter(|s| s.assignment().is_some_and(|a| a.assignee == lead))
}

fn the_lead_holds(p: &ProjectState) -> bool {
    matches!(hold(p), Some(TaskState::InProgress(_)))
}

fn waiting(p: &ProjectState) -> bool {
    p.agents().any(|a| !a.waits.is_empty())
}

#[test]
fn reflect_now_runs_beside_the_builders_task() {
    let raised: fn(&ProjectState) -> bool =
        |p| matches!(hold(p), Some(TaskState::Pending(_))) && waiting(p);
    let held: fn(&ProjectState) -> bool = |p| the_lead_holds(p) && waiting(p);
    let mut o = Open::start(&[("HOLD", raised), ("CARRY ON", held)]);
    let part = o.reflection_part();
    let before = o.state().tasks().count();

    let Reflected::Opened(first) = o.reflect_now(&part) else {
        panic!("Reflect now was refused beside the builder's task");
    };
    let s = o.state();
    assert_eq!(s.tasks().count(), before + 1);
    assert!(s.reflection_of(first).is_some());
    assert!(
        the_lead_holds(&s),
        "the builder's task is still the project lead's"
    );
    o.run
        .rt
        .block_on(o.client.wait_for(WAIT, |st| {
            let p = st.projects.get(&o.project)?;
            p.task(first)
                .is_some_and(|t| {
                    !matches!(t.state, TaskState::Pending(..) | TaskState::InProgress(..))
                })
                .then_some(())
        }))
        .expect("the reflection reports");
    assert!(
        the_lead_holds(&o.state()),
        "the builder's task is still the project lead's once the reflection reported"
    );
}
