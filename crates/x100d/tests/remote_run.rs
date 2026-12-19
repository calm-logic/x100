mod common;
mod standin;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use common::{DaemonProc, Env, WAIT};
use standin::{Says, StandIn};
use x100_client::{Client, ClientError};
use x100_core::action::{ActionState, AskMeAbout, Decision, Request, Risk};
use x100_core::control::StopTarget;
use x100_core::credential::{CredentialScope, Projects, VaultScope};
use x100_core::decision::DecisionProvider;
use x100_core::environment::EnvironmentPurpose::{self, Development, Production, Staging};
use x100_core::environment::remote::{RemoteOutcome, RemoteResult};
use x100_core::event::ProjectEvent;
use x100_core::fold::{ActionRecord, ProjectState};
use x100_core::id::{ActionId, EnvironmentId, MachineId, ProjectId, TaskId};
use x100_core::machine::MachineHealth;
use x100_core::project::SettingChange;
use x100_core::thread::{ItemBody as Item, ThreadItem};
use x100_core::tool::ToolCall;
use x100_proto::{
    AddCredential, AddMachine, ChangeProjectSetting, ConfirmMachine, DecideAction, ErrorCode,
    GrantMachine, ListMachines, PauseProject, ProbeMachine, RemoveMachine, ResumeProject,
    ScanMachine, Secret, SetMachineRiskFloor, StopWork, WithdrawMachine,
};
use x100_remote::standin::{Behaviour, Standin};

const SCRIPT: &str = r#"
[harness]
name = "fake-remote"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "SET UP REMOTE WORK" }
steps = [
  { call = { task = { raise = { title = "Build on the Mac", ask = "Build on the Mac.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "setup" },
]

TURNS[[turn]]
when = { input_contains = "SHOW THE VALUE THERE" }
steps = [
  { call = { remote_run = { environment = "mac", command = "echo remote-output-value-58213+xyz/" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting for the next command." } } } },
]

[[turn]]
when = { input_contains = "LOOK AT RUNS" }
repeat = true
steps = [
  { call = { remote_status = { operation = "{{input:Operation}}" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting for the next command." } } } },
]

[[turn]]
when = { input_contains = "STOP THE RUN" }
repeat = true
steps = [
  { call = { remote_stop = { operation = "{{input:Operation}}" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting for the next command." } } } },
]

[[turn]]
when = { input_contains = "Current task:" }
repeat = true
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the next command." } } } }]

[[turn]]
repeat = true
steps = [{ text = "ready" }]
"#;

fn script(commands: &[&str]) -> String {
    let wait = r#"{ text = "On it." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting for the next command." } } } }"#;
    let turns: String = commands
        .iter()
        .flat_map(|command| {
            let turn = |does: &str, name: &str| {
                let when = format!("{does}: {command}\n");
                format!(
                    "[[turn]]\nwhen = {{ input_contains = {when:?} }}\nrepeat = true\nsteps = [\n  \
                     {{ call = {{ remote_run = {{ environment = \"mac\", command = {command:?}{name} }} }} }},\n  \
                     {wait},\n]\n\n"
                )
            };
            [turn("RUN", ""), turn("SERVE", ", name = \"server\"")]
        })
        .collect();
    SCRIPT.replace("TURNS", &turns)
}

struct There {
    env: Env,
    mac: Standin,
    daemon: DaemonProc,
    client: Client,
    project: ProjectId,
    machine: MachineId,
    environment: EnvironmentId,
}

fn spawn(env: &Env, mac: &Standin) -> DaemonProc {
    spawn_adding(env, mac, &[])
}

fn spawn_adding(env: &Env, mac: &Standin, extra: &[(&str, String)]) -> DaemonProc {
    let mut args = env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    )));
    args.extend(["--wait-hold-secs".into(), "4".into()]);
    let programs = mac.programs_folder().display().to_string();
    let extra = [&[(x100d::SSH_PROGRAMS_ENV, programs)], extra].concat();
    DaemonProc::spawn_adding(args, &extra)
}

async fn offered(client: &Client) -> x100_core::machine::HostKey {
    let scan = ScanMachine {
        host: "mac-mini".parse().unwrap(),
        user: None,
        port: None,
    };
    client.request(scan).await.unwrap().keys.remove(0)
}

fn refusal<T: std::fmt::Debug>(answer: Result<T, ClientError>) -> (ErrorCode, String) {
    match answer {
        Err(ClientError::Rpc(e)) => (e.code, e.message),
        other => panic!("not refused: {other:?}"),
    }
}

impl There {
    async fn with(purpose: EnvironmentPurpose, risk_floor: Risk, commands: &[&str]) -> There {
        There::in_env(Env::new(), purpose, risk_floor, commands, &[]).await
    }

    async fn in_env(
        env: Env,
        purpose: EnvironmentPurpose,
        risk_floor: Risk,
        commands: &[&str],
        extra: &[(&str, String)],
    ) -> There {
        std::fs::write(env.scripts.join("fake.toml"), script(commands)).unwrap();
        let mac = Standin::in_folder(&env.dir.path().join("mac"));
        std::fs::create_dir(mac.home().join("work")).unwrap();
        let mut daemon = spawn_adding(&env, &mac, extra);
        let client = daemon.client(&env).await;
        let project = common::create_project(&client, &env, "fernleaf").await;
        let patient = x100_core::settings::DaemonSetting::TurnsWithoutProgress(250);
        client
            .request(x100_proto::SetDaemonSetting { setting: patient })
            .await
            .unwrap();
        let host_key = offered(&client).await;
        let machine = client
            .request(AddMachine {
                name: "mac".into(),
                host: "mac-mini".parse().unwrap(),
                user: None,
                port: None,
                host_key,
                risk_floor,
            })
            .await
            .unwrap()
            .machine;
        let environment = client
            .request(GrantMachine {
                project,
                name: "mac".into(),
                machine,
                workdir: Some("~/work".into()),
                purpose,
            })
            .await
            .unwrap()
            .environment;
        let there = There {
            env,
            mac,
            daemon,
            client,
            project,
            machine,
            environment,
        };
        there.say("SET UP REMOTE WORK").await;
        there.until("the lead works on a task", task).await;
        there
    }

    async fn say(&self, message: &str) {
        let sent = self.client.send_chat(self.project, message, vec![], None);
        sent.await.unwrap();
    }

    async fn call(&self, message: &str) {
        let task = self.until("a task to work on", task).await;
        self.say(&format!("{message}\nTask: {task}")).await;
    }

    async fn until<T>(&self, what: &str, f: impl Fn(&ProjectState) -> Option<T>) -> T {
        let found = common::until(&self.client, self.project, what, f);
        tokio::time::timeout(Duration::from_secs(90), found)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
    }

    async fn ask(&self, command: &str) -> ActionRecord {
        let before = self.runs_of(command).await;
        self.call(&format!("RUN: {command}")).await;
        self.ruled(command, before).await
    }

    async fn serve(&self, command: &str) -> ActionId {
        let before = self.runs_of(command).await;
        self.call(&format!("SERVE: {command}")).await;
        self.ruled(command, before).await.action.id
    }

    async fn runs_of(&self, command: &str) -> BTreeSet<ActionId> {
        let state = common::caught_up(&self.client, self.project).await;
        runs(&state, command).map(|r| r.action.id).collect()
    }

    async fn ruled(&self, command: &str, before: BTreeSet<ActionId>) -> ActionRecord {
        self.until(&format!("a ruling on {command}"), |p| {
            let record = runs(p, command).find(|r| !before.contains(&r.action.id))?;
            let ruled = !matches!(
                record.state,
                ActionState::Proposed | ActionState::Classified
            );
            ruled.then(|| record.clone())
        })
        .await
    }

    async fn ended(&self, id: ActionId) -> (RemoteResult, ActionRecord) {
        self.until(&format!("the end of {id}"), |p| {
            let record = p.action(id)?;
            let over = record.state.is_over();
            over.then(|| Some((p.remote_result(id)?.clone(), record.clone())))?
        })
        .await
    }

    async fn voided(&self, id: ActionId) {
        self.until(&format!("{id} is void"), |p| {
            (p.action(id)?.state == ActionState::Failed).then_some(())
        })
        .await
    }

    async fn decide(&self, action: ActionId, decision: Decision) -> Result<(), ClientError> {
        let project = self.project;
        let decided = DecideAction {
            project,
            action,
            decision,
        };
        self.client.request(decided).await.map(drop)
    }

    async fn thread(&self) -> Vec<ThreadItem> {
        let state = common::caught_up(&self.client, self.project).await;
        let lead = state.project().unwrap().lead;
        x100_client::thread_view::read_agent_items(&self.client, self.project, lead)
            .await
            .unwrap()
    }

    async fn block(&self, id: ActionId) -> Option<Shown> {
        let rows = self.thread().await;
        let mut blocks = rows.iter().filter_map(|row| match &row.body {
            Item::Command {
                call,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            } if *call == id.to_string() => Some(Shown {
                command: command.clone(),
                place: cwd.clone().unwrap(),
                output: output.clone().unwrap_or_default(),
                exit_code: *exit_code,
                is_error: *is_error,
                streaming: row.streaming,
            }),
            _ => None,
        });
        let only = blocks.next();
        assert!(blocks.next().is_none(), "one command has one block");
        only
    }

    async fn until_block(&self, id: ActionId, what: &str, f: impl Fn(&Shown) -> bool) -> Shown {
        let hung = std::time::Instant::now() + WAIT;
        loop {
            let block = self.block(id).await;
            match block {
                Some(block) if f(&block) => return block,
                seen => assert!(std::time::Instant::now() < hung, "never {what}: {seen:?}"),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.mac.home().join("work").join(name)
    }

    fn written(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap_or_default()
    }

    async fn until_written(&self, name: &str, text: &str) {
        let hung = std::time::Instant::now() + WAIT;
        while !self.written(name).contains(text) {
            assert!(std::time::Instant::now() < hung, "{name} never had {text}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn no_longer_written(&self, name: &str) {
        let hung = std::time::Instant::now() + WAIT;
        loop {
            let before = self.written(name);
            tokio::time::sleep(Duration::from_millis(700)).await;
            if self.written(name) == before {
                return;
            }
            assert!(std::time::Instant::now() < hung, "{name} still grows");
        }
    }

    async fn until_tried_again(&self, before: usize) {
        let hung = std::time::Instant::now() + WAIT;
        while self.sessions() <= before {
            assert!(std::time::Instant::now() < hung, "never looked up");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn sessions(&self) -> usize {
        let calls = self.mac.calls();
        calls.iter().filter(|c| c.starts_with("session ")).count()
    }

    async fn confirm_the_offered_key(&self) -> Result<(), ClientError> {
        let confirm = ConfirmMachine {
            machine: self.machine,
            host_key: offered(&self.client).await,
        };
        self.client.request(confirm).await.map(drop)
    }

    async fn withdraw(&self) {
        let withdraw = WithdrawMachine {
            project: self.project,
            environment: self.environment,
        };
        self.client.request(withdraw).await.unwrap();
    }

    fn nothing_ran(&self, file: &str) {
        assert!(!self.file(file).exists(), "{file} was written");
    }
}

#[derive(Debug)]
struct Shown {
    command: String,
    place: String,
    output: String,
    exit_code: Option<i64>,
    is_error: bool,
    streaming: bool,
}

fn runs<'a>(p: &'a ProjectState, command: &'a str) -> impl Iterator<Item = &'a ActionRecord> {
    p.remote_runs()
        .filter(move |(_, op)| op.command == command)
        .map(|(record, _)| record)
}

fn task(p: &ProjectState) -> Option<TaskId> {
    let lead = p.project()?.lead;
    let task = p.current_task(lead)?.task.id;
    p.works_on(lead, task).then_some(task)
}

const TOCKS: &str = "while :; do echo tock >> tocks; sleep 0.2; done";
const TICKS: &str = "while :; do echo tick >> ticks; sleep 0.2; done";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_runs_once_on_the_machine_and_is_one_block_in_the_thread() {
    let command = "echo built; echo warned >&2; pwd; echo once >> count; exit 3";
    let there = There::with(Development, Risk::Low, &[command]).await;
    let record = there.ask(command).await;
    let id = record.action.id;
    let (result, record) = there.ended(id).await;
    assert_eq!(result.outcome, RemoteOutcome::Exited { code: 3 });
    assert_eq!(result.survivors, Some(0));
    assert_eq!(record.state, ActionState::CarriedOut);
    assert_eq!(record.classification.unwrap().risk, Risk::Medium);
    assert_eq!(there.written("count"), "once\n");

    let block = there.until_block(id, "over", |b| !b.streaming).await;
    assert_eq!(block.command, command);
    assert_eq!(block.place, "mac:~/work");
    assert_eq!((block.exit_code, block.is_error), (Some(3), true));
    let home = there.mac.home().join("work");
    let expected = format!(
        "[stdout]\nbuilt\n{}\n[stderr]\nwarned\n[ended] exit code 3",
        home.canonicalize().unwrap().display()
    );
    assert_eq!(block.output, expected);

    let rows = there.thread().await;
    let naming: Vec<_> = rows
        .iter()
        .filter(|row| !matches!(row.body, Item::Input { .. }))
        .filter(|row| serde_json::to_string(&row.body).unwrap().contains("built"))
        .collect();
    assert_eq!(naming.len(), 1, "{naming:#?}");
    assert_eq!(there.mac.wrong_calls(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn production_always_waits_and_a_denied_command_never_runs() {
    let there = There::with(Production, Risk::Low, &["touch denied"]).await;
    let calls = there.mac.calls().len();
    let held = there.ask("touch denied").await;
    assert_eq!(held.state, ActionState::Held);
    assert_eq!(held.classification.unwrap().risk, Risk::High);
    there
        .decide(held.action.id, Decision::Denied)
        .await
        .unwrap();
    let again = there.decide(held.action.id, Decision::Approved).await;
    assert_eq!(refusal(again).0, ErrorCode::WrongState);
    tokio::time::sleep(Duration::from_millis(500)).await;
    there.nothing_ran("denied");
    assert_eq!(there.mac.calls().len(), calls, "the machine was contacted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_approval_is_one_run_of_exactly_the_command_shown() {
    let command = "echo approved >> count";
    let there = There::with(Staging, Risk::Low, &[command, "echo changed >> count"]).await;
    let held = there.ask(command).await;
    assert_eq!(held.state, ActionState::Held);
    there.nothing_ran("count");
    let id = held.action.id;
    let cards = there
        .client
        .with_state(|s| x100_client::stack::items(&s.projects[&there.project], &s.daemon));
    let card = cards
        .iter()
        .filter_map(x100_client::stack::Item::approval)
        .find(|a| a.action == id)
        .expect("the held command has an approval card");
    assert_eq!(card.kind, "remote command");
    assert_eq!(card.details, [command]);
    there.decide(id, Decision::Approved).await.unwrap();
    let (result, record) = there.ended(id).await;
    assert!(result.succeeded(), "{result:?}");
    assert_eq!(record.state, ActionState::CarriedOut);
    let twice = there.decide(id, Decision::Approved).await;
    assert_eq!(refusal(twice).0, ErrorCode::WrongState);

    let same = there.ask(command).await;
    assert_eq!(same.state, ActionState::Held);
    let changed = there.ask("echo changed >> count").await;
    assert_eq!(changed.state, ActionState::Held);
    assert_eq!(there.written("count"), "approved\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_machines_floor_holds_a_harmless_command_and_a_new_floor_voids_the_hold() {
    let there = There::with(Development, Risk::High, &["touch floored", "touch lowered"]).await;
    let held = there.ask("touch floored").await;
    assert_eq!(held.state, ActionState::Held);
    let floor = SetMachineRiskFloor {
        machine: there.machine,
        floor: Risk::Medium,
    };
    there.client.request(floor).await.unwrap();
    there.voided(held.action.id).await;
    let late = there.decide(held.action.id, Decision::Approved).await;
    assert_eq!(refusal(late).0, ErrorCode::WrongState);
    there.nothing_ran("floored");
    let (result, _) = there
        .ended(there.ask("touch lowered").await.action.id)
        .await;
    assert!(result.succeeded(), "{result:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_that_changes_during_a_hold_never_gets_the_command() {
    let there = There::with(
        Staging,
        Risk::Low,
        &[
            "touch unseen",
            "touch confirmed",
            "touch early",
            "touch after",
        ],
    )
    .await;
    let unseen = there.ask("touch unseen").await.action.id;
    let confirmed = there.ask("touch confirmed").await.action.id;
    there.mac.change_host_key();
    there.decide(unseen, Decision::Approved).await.unwrap();
    let (result, record) = there.ended(unseen).await;
    assert!(
        matches!(result.outcome, RemoteOutcome::NotRun { .. }),
        "{result:?}"
    );
    assert_eq!(record.state, ActionState::Failed);

    let noticed = there.decide(confirmed, Decision::Approved).await;
    let (code, why) = refusal(noticed);
    assert_eq!(code, ErrorCode::WrongState);
    assert!(why.contains("host key changed"), "{why}");

    there.call("RUN: touch early").await;
    there
        .until("a refusal before the key is confirmed", |p| {
            p.actions().find_map(|r| {
                let Request::Tool { call, .. } = &r.action.request else {
                    return None;
                };
                let asked = matches!(call, ToolCall::RemoteRun(i) if i.command == "touch early");
                (asked && r.state == ActionState::Failed).then_some(())
            })
        })
        .await;
    there.confirm_the_offered_key().await.unwrap();
    let held = there.ask("touch after").await.action.id;
    there.mac.change_host_key();
    there.confirm_the_offered_key().await.unwrap();
    there.voided(held).await;
    let stale = there.decide(held, Decision::Approved).await;
    assert_eq!(refusal(stale).0, ErrorCode::WrongState);
    for file in ["unseen", "confirmed", "early", "after"] {
        there.nothing_ran(file);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_credential_split_across_outputs_reaches_no_thread_no_log_and_no_agent() {
    const VALUE: &str = "remote-output-value-58213+xyz/";
    let (head, tail) = VALUE.split_at(13);
    let command = format!(
        "printf %s 'a {head}'; printf %s 'b {head}' >&2; sleep 1; printf %s '{tail} c'; printf %s '{tail} d' >&2"
    );
    let there = There::with(Development, Risk::Low, &[&command]).await;
    let add = AddCredential {
        name: "isolated".into(),
        value: Secret::new(VALUE),
        scope: CredentialScope {
            hosts: BTreeSet::from(["example.test".to_owned()]),
            commands: BTreeSet::new(),
            projects: Projects::All,
        },
        vault: VaultScope::Global,
    };
    there.client.request(add).await.unwrap();
    let id = there.ask(&command).await.action.id;
    let (result, _) = there.ended(id).await;
    assert!(result.succeeded(), "{result:?}");
    let block = there.until_block(id, "over", |b| !b.streaming).await;
    for kept in ["[stdout]\na ", " c\n", "[stderr]\nb ", " d\n"] {
        assert!(block.output.contains(kept), "{}", block.output);
    }
    assert!(!block.output.contains(head), "{}", block.output);

    there.call(&format!("LOOK AT RUNS\nOperation: {id}")).await;
    there
        .until("the agent looked at the run", |p| {
            p.actions().find_map(|r| {
                let Request::Tool { call, .. } = &r.action.request else {
                    return None;
                };
                let looked = matches!(call, ToolCall::RemoteStatus { .. });
                (looked && r.state == ActionState::CarriedOut).then_some(())
            })
        })
        .await;
    there.call("SHOW THE VALUE THERE").await;
    there
        .until("a command that carries the value is refused", |p| {
            p.actions().find_map(|r| {
                let Request::Tool { call, .. } = &r.action.request else {
                    return None;
                };
                let asked = matches!(call, ToolCall::RemoteRun(_));
                (asked && r.state == ActionState::Failed).then_some(())
            })
        })
        .await;
    let There { env, daemon, .. } = there;
    drop(daemon);
    assert_eq!(files_with(&env.data, VALUE), Vec::<PathBuf>::new());
}

fn files_with(folder: &std::path::Path, value: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            found.extend(files_with(&entry.path(), value));
        } else if kind.is_file() {
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            let here = bytes.windows(value.len()).any(|w| w == value.as_bytes());
            found.extend(here.then(|| entry.path()));
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_dies_finds_out_how_the_command_ended_and_never_runs_it_again() {
    let command = "echo started >> count; sleep 300";
    let mut there = There::with(Development, Risk::Low, &[command]).await;
    let id = there.ask(command).await.action.id;
    there.until_written("count", "started").await;
    there.daemon.kill9();
    there.daemon = spawn(&there.env, &there.mac);
    there.client = there.daemon.client(&there.env).await;
    let (result, record) = there.ended(id).await;
    assert_eq!(record.state, ActionState::Failed);
    assert!(!result.ran_to_its_end(), "{result:?}");
    assert!(result.output.is_none(), "{result:?}");
    let block = there.until_block(id, "over", |b| !b.streaming).await;
    assert!(block.is_error && block.exit_code.is_none(), "{block:?}");
    assert!(
        block.output.contains("was not seen") || block.output.contains("not known"),
        "{block:?}"
    );
    there
        .until("the lead asks for the command again", |p| {
            (runs(p, command).count() == 2).then_some(())
        })
        .await;
    there.until_written("count", &"started\n".repeat(2)).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asked = there.runs_of(command).await.len();
    assert_eq!(there.written("count"), "started\n".repeat(asked), "{asked}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_connection_is_looked_up_and_the_command_is_never_sent_again() {
    let command = "echo started >> count; echo seen; sleep 300";
    let there = There::with(Development, Risk::Low, &[command]).await;
    there.mac.behave(Behaviour::LosesLink);
    let id = there.ask(command).await.action.id;
    there
        .until_block(id, "heard", |b| b.output.contains("seen"))
        .await;
    there.mac.behave(Behaviour::Reachable);
    there.mac.cut_link();
    let (result, record) = there.ended(id).await;
    assert_eq!(result.outcome, RemoteOutcome::LinkDropped);
    assert!(!result.ran_to_its_end(), "{result:?}");
    assert_eq!(record.state, ActionState::Failed);
    let block = there.until_block(id, "over", |b| !b.streaming).await;
    assert!(block.is_error && block.exit_code.is_none(), "{block:?}");
    assert!(block.output.contains("seen"), "{block:?}");
    assert_eq!(there.written("count"), "started\n");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_command_is_void_after_a_restart() {
    let mut there = There::with(Staging, Risk::Low, &["touch later"]).await;
    let id = there.ask("touch later").await.action.id;
    there.daemon.kill9();
    there.daemon = spawn(&there.env, &there.mac);
    there.client = there.daemon.client(&there.env).await;
    there.voided(id).await;
    let late = there.decide(id, Decision::Approved).await;
    assert_eq!(refusal(late).0, ErrorCode::WrongState);
    there.nothing_ran("later");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_named_run_goes_on_in_the_background_until_the_agent_stops_it() {
    let there = There::with(Development, Risk::Low, &[TICKS, "echo beside"]).await;
    let id = there.serve(TICKS).await;
    there.until_written("ticks", "tick").await;
    let next = there.ask("echo beside").await.action.id;
    assert!(there.ended(next).await.0.succeeded());
    let state = common::caught_up(&there.client, there.project).await;
    assert_eq!(state.action(id).unwrap().state, ActionState::Allowed);

    there.call(&format!("STOP THE RUN\nOperation: {id}")).await;
    let (result, _) = there.ended(id).await;
    assert_eq!(
        result.outcome,
        RemoteOutcome::Stopped {
            why: "the agent stopped it".into()
        }
    );
    assert_eq!(result.survivors, Some(0));
    there.no_longer_written("ticks").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_command_tells_the_inbox_once_how_it_ended() {
    let there = There::with(
        Development,
        Risk::Low,
        &["sleep 6; echo finished", "echo quick"],
    )
    .await;
    let id = there.ask("sleep 6; echo finished").await.action.id;
    let (result, _) = there.ended(id).await;
    assert!(result.succeeded(), "{result:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(told(&there, id).await, 1);
    let quick = there.ask("echo quick").await.action.id;
    there.ended(quick).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(told(&there, quick).await, 0);
}

async fn told(there: &There, id: ActionId) -> usize {
    let log = x100_proto::LogId::Project(there.project);
    let page = there
        .client
        .request(x100_proto::ReadLog {
            log,
            page: x100_proto::Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap();
    let x100_proto::LogPage::Project { events } = page else {
        panic!("a project's log");
    };
    events
        .iter()
        .filter(|e| {
            let ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered { what, .. },
                ..
            } = &e.event
            else {
                return false;
            };
            matches!(what, x100_core::inbox::InboxItem::Finished { action, .. } if *action == id)
        })
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_the_work_ends_commands_in_front_and_behind() {
    let there = There::with(Development, Risk::Low, &[TICKS, TOCKS]).await;
    let behind = there.serve(TICKS).await;
    let front = there.ask(TOCKS).await.action.id;
    there.until_written("ticks", "tick").await;
    there.until_written("tocks", "tock").await;
    let task = there.until("the task", task).await;
    let stop = StopWork {
        project: there.project,
        target: StopTarget::Task(task),
    };
    there.client.request(stop).await.unwrap();
    for id in [behind, front] {
        let (result, record) = there.ended(id).await;
        assert!(
            matches!(result.outcome, RemoteOutcome::Stopped { .. }),
            "{result:?}"
        );
        assert_eq!(record.state, ActionState::Failed);
    }
    there.no_longer_written("ticks").await;
    there.no_longer_written("tocks").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pausing_the_project_ends_its_background_runs_and_so_does_stopping_the_daemon() {
    let mut there = There::with(Development, Risk::Low, &[TICKS]).await;
    let paused = there.serve(TICKS).await;
    there.until_written("ticks", "tick").await;
    let project = there.project;
    there
        .client
        .request(PauseProject { project })
        .await
        .unwrap();
    let (result, _) = there.ended(paused).await;
    assert!(
        matches!(&result.outcome, RemoteOutcome::Stopped { why } if why.contains("paused")),
        "{result:?}"
    );
    there.no_longer_written("ticks").await;
    there
        .client
        .request(x100_proto::ResumeProject { project })
        .await
        .unwrap();
    let left = there.serve(TICKS).await;
    there
        .until("the second run", |p| {
            (p.action(left)?.state == ActionState::Allowed).then_some(())
        })
        .await;
    there.daemon.terminate();
    there.no_longer_written("ticks").await;
    there.daemon = spawn(&there.env, &there.mac);
    there.client = there.daemon.client(&there.env).await;
    let (result, record) = there.ended(left).await;
    assert!(
        matches!(result.outcome, RemoteOutcome::Stopped { .. }),
        "{result:?}"
    );
    assert_eq!(record.state, ActionState::Failed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_in_use_keeps_its_key_and_its_place_until_the_grant_is_withdrawn() {
    let there = There::with(Development, Risk::Low, &[TICKS]).await;
    let machine = there.machine;
    let id = there.serve(TICKS).await;
    there.until_written("ticks", "tick").await;
    there.mac.change_host_key();
    let (code, why) = refusal(there.confirm_the_offered_key().await);
    assert_eq!(code, ErrorCode::WrongState);
    assert!(why.contains("runs on this machine"), "{why}");
    let removed = there.client.request(RemoveMachine { machine }).await;
    assert_eq!(refusal(removed).0, ErrorCode::WrongState);

    there.withdraw().await;
    let (result, _) = there.ended(id).await;
    assert!(
        matches!(&result.outcome, RemoteOutcome::Stopped { why } if why.contains("taken away")),
        "{result:?}"
    );
    there.no_longer_written("ticks").await;
    there.confirm_the_offered_key().await.unwrap();
    let health = there.client.request(ProbeMachine { machine }).await;
    assert!(matches!(
        health.unwrap().health,
        MachineHealth::Reachable { .. }
    ));
    there
        .client
        .request(RemoveMachine { machine })
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hold_is_void_once_the_grant_is_withdrawn() {
    let there = There::with(Staging, Risk::Low, &["touch withdrawn"]).await;
    let id = there.ask("touch withdrawn").await.action.id;
    there.withdraw().await;
    there.voided(id).await;
    let late = there.decide(id, Decision::Approved).await;
    assert_eq!(refusal(late).0, ErrorCode::WrongState);
    there.nothing_ran("withdrawn");
    assert_eq!(told(&there, id).await, 1);
}

const UNLISTED: &str = "aws s3 ls s3://client-data";
const HEARD_THEN_LONG: &str = "echo started >> count; echo seen; sleep 300";

async fn lost_to(there: &There, then: Behaviour) -> ActionId {
    there.mac.behave(Behaviour::LosesLink);
    let id = there.ask(HEARD_THEN_LONG).await.action.id;
    there
        .until_block(id, "heard", |b| b.output.contains("seen"))
        .await;
    there.mac.behave(then);
    let before = there.sessions();
    there.mac.cut_link();
    there.until_tried_again(before).await;
    id
}

async fn ended_unknown(there: &There, id: ActionId) {
    let (result, record) = there.ended(id).await;
    let RemoteOutcome::Unknown { why } = &result.outcome else {
        panic!("{result:?}");
    };
    assert!(why.contains("another address or host key"), "{why}");
    assert_eq!(result.survivors, None);
    assert_eq!(record.state, ActionState::Failed);
    let block = there.until_block(id, "over", |b| !b.streaming).await;
    assert!(!block.output.contains("did not run"), "{block:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replacement_machine_is_never_asked_about_a_command_sent_to_the_old_one() {
    let there = There::with(Development, Risk::Low, &[HEARD_THEN_LONG]).await;
    let id = lost_to(&there, Behaviour::NoKeyAccepted).await;
    there.mac.replace();
    there.mac.behave(Behaviour::Reachable);
    there.confirm_the_offered_key().await.unwrap();
    ended_unknown(&there, id).await;
    assert!(
        !there.mac.home().join(".x100-remote").exists(),
        "the replacement was asked"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_replaced_while_it_is_asked_does_not_answer_for_the_old_one() {
    let there = There::with(Development, Risk::Low, &[HEARD_THEN_LONG]).await;
    let id = lost_to(&there, Behaviour::ConnectsSlowly).await;
    there.mac.replace();
    there.confirm_the_offered_key().await.unwrap();
    ended_unknown(&there, id).await;
    assert!(
        !there.mac.home().join(".x100-remote").exists(),
        "the replacement received the recovery command"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_reports_a_changed_host_key_without_a_separate_probe() {
    let there = There::with(Development, Risk::Low, &[HEARD_THEN_LONG]).await;
    let id = lost_to(&there, Behaviour::ConnectsSlowly).await;
    there.mac.replace();
    let until = std::time::Instant::now() + WAIT;
    loop {
        let listed = there.client.request(ListMachines {}).await.unwrap();
        let machine = listed
            .machines
            .iter()
            .find(|m| m.id == there.machine)
            .unwrap();
        if machine.health == Some(MachineHealth::HostKeyChanged) {
            break;
        }
        assert!(std::time::Instant::now() < until, "no key warning");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    there.confirm_the_offered_key().await.unwrap();
    ended_unknown(&there, id).await;
    assert!(!there.mac.home().join(".x100-remote").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_that_is_over_before_the_machine_answers_still_ends_the_command() {
    let there = There::with(Development, Risk::Low, &[TICKS]).await;
    there.mac.behave(Behaviour::ResolvesSlowly);
    let id = there.serve(TICKS).await;
    assert_eq!(there.sessions(), 0);
    let project = there.project;
    there
        .client
        .request(PauseProject { project })
        .await
        .unwrap();
    there
        .client
        .request(ResumeProject { project })
        .await
        .unwrap();
    assert_eq!(
        there.sessions(),
        0,
        "the machine was reached before the pause"
    );
    let (result, _) = there.ended(id).await;
    assert_eq!(
        result.outcome,
        RemoteOutcome::Stopped {
            why: "the project is paused".into()
        }
    );
    there.no_longer_written("ticks").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stricter_setting_made_while_the_decision_model_answers_holds_the_command() {
    let env = Env::new();
    let model = StandIn::start(env.dir.path()).await;
    let host = DecisionProvider::Gemini.host();
    let extra = [
        (
            x100d::PROXY_RESOLVE_ENV,
            format!("{host}=127.0.0.1:{}", model.port),
        ),
        (x100d::PROXY_UPSTREAM_CA_ENV, model.ca.display().to_string()),
    ];
    let there = There::in_env(env, Development, Risk::Low, &[UNLISTED], &extra).await;
    there.mac.replace_tool("aws", "touch ran");
    let key = "remote-decision-test-key";
    let provider = DecisionProvider::Gemini;
    there
        .client
        .connect_decision_model(provider, key)
        .await
        .unwrap();
    model.say(Says::LabelsWhenTold {
        kind: "none_of_these",
        risk: "low",
        confidence: 0.99,
    });
    let asked = || {
        let received = model.received();
        received
            .iter()
            .filter(|r| r.body.to_string().contains("client-data") && !r.is_turn_route())
            .count()
    };
    there.call(&format!("RUN: {UNLISTED}")).await;
    let hung = std::time::Instant::now() + WAIT;
    while asked() == 0 {
        assert!(
            std::time::Instant::now() < hung,
            "the model was never asked"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let stricter = ChangeProjectSetting {
        project: there.project,
        change: SettingChange::AskMeAbout(AskMeAbout::MediumAndUp),
    };
    there.client.request(stricter).await.unwrap();
    model.tell();
    let record = there.ruled(UNLISTED, BTreeSet::new()).await;
    assert_eq!(record.classification.unwrap().risk, Risk::Medium);
    assert_eq!(record.state, ActionState::Held);
    there.nothing_ran("ran");
}
