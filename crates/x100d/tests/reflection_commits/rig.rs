use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::*;
use x100_client::Client;
use x100_core::driver::Purpose;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::task::TaskState;
use x100_proto::{LogId, LogPage, Page, ReadLog};

/// Reflection waits on several turns.
pub const LONG: Duration = Duration::from_secs(180);

/// What the CEO does before reflecting. `reflection` is the steps of the CEO's reflection turn.
pub fn script(reflection: &str) -> String {
    format!(
        r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ input_contains = "\nBRIEF" }}
repeat = true
steps = [
  {{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "Business requirements\n## Request\nWrite the greeting." }} }} }},
  {{ call = {{ raise_task = {{ title = "BRIEF", ask = "Write the greeting.", attachments = [], serves = {{ spec = "brd", section = "Request" }} }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ form_team = {{ leads = [{{ role = "Greetings", charter = "Greets.", effort = {{ min = "low", max = "high" }}, budget = 200000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Greetings}}}}" }}, task = {{ new = {{ title = "Greet the builder", ask = "A greeting in greeting.txt.", attachments = [] }} }}, effort = "low" }} }}, save = "greet" }},
  {{ call = {{ remember = {{ note = "deploys", body = "Deploys go by hand.", sources = [1] }} }} }},
  {{ call = {{ remember = {{ note = "host", body = "The host is box-7, in the north rack of the second room on the left.", sources = [1] }} }} }},
  {{ call = {{ remember = {{ note = "lunch", body = "The builder eats lunch at noon every day, at the cafe on the corner by the station.", sources = [1] }} }} }},
  {{ usage = {{ input = 100, output = 20, cost_micros = 1234 }} }},
  {{ call = {{ wait = {{ task = "{{{{requested.task}}}}", progress = {{ note = "The greeting is with Greetings.", done = 20 }} }} }} }},
]

# The chief hands the greeting to a Greetings lead, which hands it to a worker under the title the
# reflection replays; each reports once it accepts the report from below.
[[turn]]
when = {{ start_pack_contains = "ROLE: Greeter\n", input_contains = "A task for you: Write the greeting" }}
repeat = true
steps = [
  {{ write = "greeting.txt", content = "hello" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Greeting written." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Greetings\n", input_contains = "A task for you: Greet the builder" }}
repeat = true
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Greeter", charter = "Writes greetings." }} }}, task = {{ new = {{ title = "Write the greeting", ask = "greeting.txt, saying hello.", attachments = [] }} }}, effort = "low" }} }}, save = "greet" }},
  {{ call = {{ wait = {{ task = "{{{{input:Task}}}}", progress = {{ note = "The greeting is with a worker.", done = 20 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Greetings\n", input_contains = "Greeting written." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "The greeting is in." }} }} }},
]


[[turn]]
when = {{ input_contains = "The greeting is in." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Wrote the greeting.", coverage = [{{ spec = "BRD: Request", requirement = "Write the greeting", met = true, how = "Reviewed the greeting written by the Greeter." }}] }} }} }},
]

[[turn]]
when = {{ input_contains = "Reflect on the last piece of work" }}
repeat = true
steps = [
  {{ call = {{ read_log = {{ from = 1 }} }}, save = "log" }},
  {{ call = {{ read_memories = {{ agent = "{{{{pack:Your id}}}}" }} }}, save = "mem" }},
{reflection}
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Reflected." }} }} }},
]

# Other notices cost nothing.
[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"##
    )
}

/// A skill as reflection proposes it, with its front matter.
pub fn skill_body(name: &str, line: &str) -> String {
    format!("---\\nname: {name}\\ndescription: How to {name}.\\n---\\n\\n{line}\\n")
}

/// The daemon's arguments: the fake clock, so a run's time is the same in each arm, and a seed,
/// so each run of the test makes the same choices.
fn args(env: &Env) -> Vec<std::ffi::OsString> {
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), "1794000000000".into()]);
    args.extend(["--seed".into(), "7".into()]);
    args
}

pub struct Rig {
    pub _env: Env,
    pub _daemon: DaemonProc,
    pub client: Client,
    pub project: ProjectId,
    pub ceo: AgentId,
    pub dir: PathBuf,
}

impl Rig {
    /// A project whose CEO has done the brief. `extra` is put in the daemon's environment.
    pub async fn start(name: &str, script: &str, extra: &[(&str, String)]) -> Rig {
        let env = Env::new();
        std::fs::write(env.scripts.join("fake.toml"), script).unwrap();
        let daemon = DaemonProc::spawn_adding(args(&env), extra);
        let client = env.client().await;
        let project = create_project(&client, &env, name).await;
        let ceo = client.project(project).unwrap().project().unwrap().ceo;
        client
            .send_chat(project, "BRIEF", vec![], None)
            .await
            .unwrap();
        client
            .wait_for(LONG, |s| {
                s.projects.get(&project)?.tasks().find_map(|t| {
                    (t.task.title == "BRIEF" && matches!(t.state, TaskState::Done(..)))
                        .then_some(t.task.id)
                })
            })
            .await
            .expect("the brief is done and accepted");
        let dir = PathBuf::from(env.project_dir(name));
        let rig = Rig {
            _env: env,
            _daemon: daemon,
            client,
            project,
            ceo,
            dir,
        };
        rig.idle().await;
        rig
    }

    /// Waits until the CEO has nothing waiting.
    pub async fn idle(&self) {
        self.client
            .wait_for(LONG, |s| {
                let p = s.projects.get(&self.project)?;
                let ceo = p.agent(self.ceo)?;
                let busy = p.drivers().any(|d| {
                    d.state.is_live()
                        && (d.state == x100_core::driver::DriverState::Running
                            || d.driver.purpose != Purpose::Work)
                });
                (ceo.inbox.is_empty() && !busy).then_some(())
            })
            .await
            .expect("the project goes quiet");
    }

    pub async fn reflect(&self) -> TaskId {
        let task = self
            .client
            .reflect(self.project)
            .await
            .expect("reflect now");
        self.client
            .wait_for(LONG, |s| {
                let p = s.projects.get(&self.project)?;
                let done = matches!(p.task(task)?.state, TaskState::Done(..));
                done.then_some(())
            })
            .await
            .expect("the reflection is done");
        self.idle().await;
        task
    }

    pub async fn events(&self) -> Vec<Envelope<ProjectEvent>> {
        let mut all = Vec::new();
        let mut after: Option<Seq> = None;
        loop {
            let page = self
                .client
                .request(ReadLog {
                    log: LogId::Project(self.project),
                    page: Page::OldestFirst { after, limit: 1000 },
                })
                .await
                .unwrap();
            let LogPage::Project { events } = page else {
                panic!("a project's log")
            };
            let Some(last) = events.last().map(|e| e.seq) else {
                return all;
            };
            after = Some(last);
            all.extend(events);
        }
    }
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}
