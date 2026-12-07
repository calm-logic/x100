#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::*;
use x100_client::Client;
use x100_core::driver::DriverState;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::{AgentId, DriverId, ProjectId, TaskId};
use x100_core::settings::DaemonSetting;
use x100_core::thread::{ItemBody as Item, ThreadItem as Entry};
use x100_core::time::Timestamp;
use x100_proto::{
    CreateProject, LogId, LogPage, Page, ReadLog, ReadStartPack, ReadTranscript, SetClock,
    SetDaemonSetting,
};

pub const START: Timestamp = Timestamp::from_millis(1_794_000_000_000);

pub const CHEAP: &str = "fake-anthropic";
pub const DEAR: &str = "fake-openai";

fn harness(name: &str, model: &str, input: f64, output: f64, turns: &str) -> String {
    format!(
        r#"
[harness]
name = "{name}"

[[model]]
model = "{model}"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = {{ input = {input}, output = {output} }}

{turns}

# Anything else, such as a worker's report reaching the CEO, is noted.
[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"#
    )
}

pub fn set_up(word: &str) -> String {
    format!(
        r#"
[[turn]]
when = {{ input_contains = "\nSCENARIO {word}" }}
repeat = true
steps = [
  {{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "Business requirements\n## Request\nHand work between drivers." }} }} }},
  {{ call = {{ raise_task = {{ title = "SCENARIO {word}", ask = "{word}: the work.", attachments = [], serves = {{ spec = "brd", section = "Request" }} }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ message = {{ to = "builder", body = "Ready for {word}?", attachments = [] }} }} }},
  {{ call = {{ wait = {{ task = "{{{{requested.task}}}}", progress = {{ note = "Waiting for the builder to begin.", done = 0 }} }} }} }},
]
"#
    )
}

pub struct Rig {
    pub env: Env,
    pub daemon: DaemonProc,
    pub client: Client,
    pub project: ProjectId,
    pub ceo: AgentId,
    pub dir: PathBuf,
}

pub fn args(env: &Env) -> Vec<std::ffi::OsString> {
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), START.as_millis().to_string().into()]);
    args.extend(["--seed".into(), "7".into()]);
    args
}

pub fn write_turns(env: &Env, provider: &str, turns: &str) {
    let (file, model, input, output) = match provider {
        CHEAP => ("anthropic.toml", "fake-a", 1.0, 5.0),
        DEAR => ("openai.toml", "fake-o", 2.0, 8.0),
        other => panic!("no provider {other}"),
    };
    std::fs::write(
        env.scripts.join(file),
        harness(provider, model, input, output, turns),
    )
    .unwrap();
}

impl Rig {
    pub async fn start(name: &str, turns: &str) -> Rig {
        Rig::start_on(name, turns, turns, args).await
    }

    pub async fn start_on(
        name: &str,
        cheap: &str,
        dear: &str,
        args: impl Fn(&Env) -> Vec<std::ffi::OsString>,
    ) -> Rig {
        let env = Env::new();
        std::fs::remove_file(env.scripts.join("fake.toml")).unwrap();
        write_turns(&env, CHEAP, cheap);
        write_turns(&env, DEAR, dear);
        let daemon = DaemonProc::spawn(args(&env));
        let client = env.client().await;
        client
            .request(SetDaemonSetting {
                setting: DaemonSetting::TurnsWithoutProgress(5),
            })
            .await
            .unwrap();
        std::fs::create_dir_all(env.project_dir(name)).unwrap();
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local {
                    path: env.project_dir(name),
                },
                settings: None,
            })
            .await
            .unwrap()
            .project;
        let ceo = client
            .wait_for(WAIT, |s| Some(s.projects.get(&project)?.project()?.ceo))
            .await
            .unwrap();
        let dir = PathBuf::from(env.project_dir(name));
        Rig {
            env,
            daemon,
            client,
            project,
            ceo,
            dir,
        }
    }

    pub async fn brief(&self, word: &str) -> TaskId {
        self.client
            .send_chat(self.project, &format!("SCENARIO {word}"), vec![], None)
            .await
            .unwrap();
        let (task, question) = self
            .until("the chief is ready to begin", |p| {
                let task = p
                    .tasks()
                    .find(|t| t.task.title == format!("SCENARIO {word}"))?;
                let question = p
                    .messages()
                    .find(|m| m.message.body == format!("Ready for {word}?"))?;
                let chief = p.agent(self.ceo)?;
                (!chief.waits.is_empty()).then_some((task.task.id, question.message.id))
            })
            .await;
        self.client
            .send_chat(
                self.project,
                &format!("A task for you: SCENARIO {word}\nTask: {task}"),
                vec![],
                Some(question),
            )
            .await
            .unwrap();
        task
    }

    pub fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    pub async fn until<T>(&self, what: &str, f: impl Fn(&ProjectState) -> Option<T>) -> T {
        let project = self.project;
        match self
            .client
            .wait_for(WAIT, |s| f(s.projects.get(&project)?))
            .await
        {
            Ok(v) => v,
            Err(_) => {
                let drivers: Vec<_> = self
                    .state()
                    .drivers()
                    .map(|d| (d.driver.id, d.state.clone()))
                    .collect();
                panic!("timed out waiting until {what}; drivers: {drivers:?}")
            }
        }
    }

    pub fn drivers_of(&self, agent: AgentId) -> Vec<DriverRecord> {
        let s = self.state();
        s.agent(agent)
            .map(|a| {
                a.drivers
                    .iter()
                    .filter_map(|d| s.driver(*d).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn provider(&self, driver: DriverId) -> String {
        let harness = self.state().driver(driver).unwrap().driver.harness;
        self.client
            .with_state(|s| s.daemon.harness(harness).map(|h| h.kind.clone()))
            .map(|kind| match kind {
                x100_core::harness::HarnessKind::Custom { name } => name,
                other => format!("{other:?}"),
            })
            .expect("the harness is registered")
    }

    pub async fn nth_driver(
        &self,
        agent: AgentId,
        n: usize,
        f: impl Fn(&DriverState) -> bool,
    ) -> DriverId {
        self.until(&format!("driver {n} of {agent}"), |p| {
            let d = *p.agent(agent)?.drivers.get(n - 1)?;
            f(&p.driver(d)?.state).then_some(d)
        })
        .await
    }

    pub async fn begins(&self, agent: AgentId, name: &str) -> DriverId {
        self.recorded(
            agent,
            &format!("{agent} begins {name}"),
            |e| matches!(&e.body, Item::ToolCall { name: n, .. } if n == name),
        )
        .await
    }

    pub async fn wrote(&self, agent: AgentId, item: &Item) -> DriverId {
        self.recorded(agent, &format!("{agent} writes {item:?}"), |e| {
            e.body == *item
        })
        .await
    }

    async fn recorded(&self, agent: AgentId, what: &str, f: impl Fn(&Entry) -> bool) -> DriverId {
        let until = std::time::Instant::now() + WAIT;
        loop {
            if let Some(e) = self.transcript(agent).await.iter().find(|e| f(e))
                && let Some(driver) = e.driver_id
            {
                return driver;
            }
            assert!(std::time::Instant::now() < until, "timed out: {what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn drivers_since(&self, agent: AgentId, first: DriverId) -> Vec<DriverRecord> {
        let all = self.drivers_of(agent);
        let at = all
            .iter()
            .position(|d| d.driver.id == first)
            .expect("the driver is the agent's");
        all[at..].to_vec()
    }

    pub fn kill(&self, driver: DriverId) {
        let pids: Vec<u32> = self
            .env
            .recorded_pids()
            .into_iter()
            .filter(|(owner, _)| *owner == driver.to_string())
            .map(|(_, pid)| pid)
            .collect();
        assert!(!pids.is_empty(), "{driver} has a process on record");
        for pid in pids {
            let group = nix::unistd::Pid::from_raw(pid as i32);
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }
    }

    pub async fn transcript(&self, agent: AgentId) -> Vec<Entry> {
        let mut out = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .client
                .request(ReadTranscript {
                    project: self.project,
                    agent,
                    after,
                    limit: 500,
                })
                .await
                .unwrap();
            let Some(last) = page.entries.last().map(|e| e.position) else {
                return out;
            };
            after = Some(last);
            out.extend(page.entries.into_iter().map(|e| e.entry));
        }
    }

    pub async fn start_pack(&self, driver: DriverId) -> String {
        self.client
            .request(ReadStartPack {
                project: self.project,
                driver,
            })
            .await
            .expect("a start pack")
            .text
    }

    pub async fn log(&self) -> Vec<Envelope<ProjectEvent>> {
        let mut out = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .client
                .request(ReadLog {
                    log: LogId::Project(self.project),
                    page: Page::OldestFirst { after, limit: 2000 },
                })
                .await
                .unwrap();
            let LogPage::Project { events } = page else {
                panic!("a project's log")
            };
            let Some(last) = events.last().map(|e| e.seq) else {
                return out;
            };
            after = Some(last);
            out.extend(events);
        }
    }

    pub async fn clock_to(&self, at: Timestamp) {
        self.client.request(SetClock { at }).await.unwrap();
    }

    pub fn worktree(&self, agent: AgentId) -> PathBuf {
        let git = x100_store::Git::new(&self.dir);
        match self.drivers_of(agent).last().and_then(|d| d.driver.task) {
            Some(t) => git.task_worktree_path(agent, t),
            None => git.worktree_path(agent),
        }
    }

    pub async fn kill_and_restart_daemon(&mut self) {
        self.daemon.kill9();
        self.daemon = DaemonProc::spawn(args(&self.env));
        self.client = self.env.client().await;
        let project = self.project;
        self.client
            .wait_for(WAIT, |s| s.projects.get(&project).map(|_| ()))
            .await
            .expect("the project is back");
    }

    pub async fn finish(mut self) {
        let pids: Vec<u32> = self
            .env
            .recorded_pids()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        self.daemon.terminate();
        gone(&pids).await;
    }
}
