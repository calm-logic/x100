#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use x100_core::action::Request;
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{HarnessKind, ModelOffer, Support};
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::{AgentId, HarnessId, ProjectId, TaskId};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::{SettingChange, Settings as ProjectSettings};
use x100_core::run::{Lease, LeaseState};
use x100_core::settings::DaemonSettings;
use x100_core::task::{Outcome, TaskState};
use x100_core::thread::{InputKind, ItemBody, ReadState};
use x100_core::time::{Clock, FakeClock};
use x100_core::tool::ToolCall;
use x100_harness::claude::{ClaudeCode, ClaudeCodeConfig};
use x100_harness::codex::{Codex, CodexConfig};
use x100_harness::testing::{Block, FakeProvider, Reply};
use x100_harness::{ConnectionHandle, ConnectionSpec, Harness, StartError};
use x100_jobs::Scheduler;
use x100_orch::{Config, Desk, Orchestrator, ProcessRegistry, ToolServer};
use x100_store::ProjectStore;

const HARNESS: HarnessId = HarnessId::from_u128(11);
const PATIENCE: Duration = Duration::from_secs(120);
const BRD: &str = "# BRD\n\nA one-page site for Fernleaf.\n";

struct Run {
    dir: tempfile::TempDir,
    store: ProjectStore,
    project: ProjectId,
    lead: AgentId,
    orch: Orchestrator,
    desk: Arc<Desk>,
    _tools: ToolServer,
    provider: FakeProvider,
    model: HarnessModel,
}

struct WithEnv {
    inner: Arc<dyn Harness>,
    env: Vec<(String, String)>,
}

#[async_trait::async_trait]
impl Harness for WithEnv {
    fn kind(&self) -> HarnessKind {
        self.inner.kind()
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.inner.models()
    }

    fn supports(&self) -> Support {
        self.inner.supports()
    }

    async fn start(&self, mut spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        spec.env.extend(self.env.iter().cloned());
        self.inner.start(spec).await
    }
}

impl Run {
    async fn start(
        model: &str,
        serial: bool,
        harness: impl FnOnce(&FakeProvider, Arc<dyn Clock>) -> Arc<dyn Harness>,
        key: (&str, &str),
    ) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let clock = FakeClock::new(common::START);
        let shared: Arc<dyn Clock> = Arc::new(clock);
        let store = ProjectStore::open(&dir.path().join("store"), Arc::clone(&shared)).unwrap();
        let code = dir.path().join("fernleaf");
        x100_store::Git::new(code.clone()).prepare().unwrap();
        let lead = x100_orch::new_id(&*shared, AgentId::new);
        let created = ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: ProjectSettings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(5),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                effort: EffortRange::FULL,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: Default::default(),
                allowed: Default::default(),
            },
        };
        let identity = x100_core::project::Identity {
            name: "Fernleaf".into(),
            intent: "A waitlist page for a plant shop.".into(),
        };
        store
            .log
            .append_all(vec![
                (Actor::Builder, created),
                (Actor::Builder, ProjectEvent::CodeDirSet { dir: code }),
                (Actor::Agent(lead), ProjectEvent::Renamed(identity)),
            ])
            .unwrap();

        let provider = FakeProvider::start().await.unwrap();
        let (daemon, daemon_jobs) = common::daemon_log(
            &dir.path().join("daemon"),
            Arc::clone(&shared),
            &DaemonSettings {
                run_without_sandbox: true,
                ..DaemonSettings::default()
            },
        );
        let settings = common::settings_of(&daemon);
        let desk = Desk::new(Arc::clone(&settings), x100_vault::Redactor::for_values(&[]));
        let tools = ToolServer::start(Arc::clone(&desk)).await.unwrap();
        let harness = harness(&provider, Arc::clone(&shared));
        let (processes, _) =
            ProcessRegistry::open_and_reap(dir.path().join("connections.json")).unwrap();
        let env = vec![
            ("HOME".into(), home.display().to_string()),
            (key.0.into(), key.1.into()),
            ("HTTPS_PROXY".into(), provider.url()),
            ("HTTP_PROXY".into(), provider.url()),
            ("NO_PROXY".into(), "127.0.0.1,localhost".into()),
        ];
        let harness: Arc<dyn Harness> = Arc::new(WithEnv {
            inner: harness,
            env,
        });
        let harnesses = HashMap::from([(HARNESS, harness)]);
        common::add_harnesses(&daemon, &harnesses, &[]);
        let orch = Orchestrator::new(Config {
            clock: Arc::clone(&shared),
            harnesses,
            machine: common::MACHINE,
            machines: x100_orch::Machines::new(Err("No remote machine in this test".into())),
            daemon,
            daemon_jobs,
            settings,
            processes: Arc::new(processes),
            desk: Arc::clone(&desk),
            containment: common::uncontained(dir.path()),
            redactor: x100_vault::Redactor::for_values(&[]),
            serial,
            room: Arc::new(|| None),
            room_recheck: std::time::Duration::from_secs(30),
            wait_hold: x100_orch::WAIT_HOLD,
            data_dir: dir.path().join("data"),
        });
        let project = ProjectId::from_u128(1);
        orch.attach(
            project,
            store.clone(),
            Scheduler::new(store.log.clone(), shared),
        );
        Run {
            dir,
            store,
            project,
            lead,
            orch,
            desk,
            _tools: tools,
            provider,
            model: HarnessModel {
                harness: HARNESS,
                model: ModelName(model.into()),
            },
        }
    }

    async fn until(&self, what: &str, done: impl Fn(&ProjectState) -> bool) {
        let (_, mut events) = self.store.log.snapshot_and_follow();
        while !self.store.log.with_state(&done) {
            match tokio::time::timeout(PATIENCE, events.recv()).await {
                Ok(Some(_)) => {}
                _ => panic!(
                    "timed out waiting until {what}; the model was asked {} times, the tools \
                     refused {:?}",
                    self.provider.requests().len(),
                    self.desk.refusals()
                ),
            }
        }
    }

    async fn brief(&self, replies: impl FnOnce(TaskId) -> Vec<Reply>) -> TaskId {
        let lead = self
            .store
            .log
            .with_state(|s| s.project().map(|p| p.lead))
            .expect("a project lead");
        let task = TaskId::from_u128(0x5eed);
        let opened = ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id: task,
                title: "Write the BRD".into(),
                ask: "Write the BRD, then report.".into(),
                part: None,
                conversation: None,
                raised_by: x100_core::party::Party::Agent(lead),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                reuse: None,
                delegator: x100_core::party::Party::Builder,
                assignee: lead,
                effort: x100_core::effort::Effort::High,
                image_generation: false,
                models: vec![],
                parent_tier: None,
                parent_run: None,
                handed_from: None,
            }),
        };
        self.store.log.append(Actor::Agent(lead), opened).unwrap();
        self.orch
            .send_chat(
                self.project,
                "Write the BRD, then report.".into(),
                vec![],
                None,
            )
            .await
            .unwrap();
        for reply in replies(task) {
            self.provider.reply(reply);
        }
        let allow = ProjectEvent::SettingChanged(SettingChange::Allow {
            harness: self.model.harness,
            allowed: true,
        });
        self.store.log.append(Actor::Builder, allow).unwrap();
        task
    }

    async fn check(self, task: TaskId) {
        self.until("the brief's task is done", |s| {
            matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
        })
        .await;
        self.until("the turn ends", |s| {
            s.leases()
                .all(|d| d.state != LeaseState::Running && d.state != LeaseState::Starting)
        })
        .await;
        let s = self.store.log.state();
        let leases: Vec<Lease> = s.agent(self.lead).unwrap().leases.clone();
        assert_eq!(leases.len(), 1, "one connection did it all");
        let lease = leases[0];
        assert_eq!(s.lease(lease).unwrap().grant.harness, HARNESS);

        let said: Vec<_> = s
            .messages()
            .filter(|m| m.message.route == x100_core::message::Route::LeadToBuilder)
            .collect();
        assert_eq!(said.len(), 1, "{said:#?}");
        assert_eq!(said[0].message.body, BRD.trim());
        assert_eq!(
            said[0].message.written.as_ref().map(|w| w.run),
            Some(lease.run),
            "it is the run's own words"
        );
        let Some(TaskState::Done(_, report)) = s.task(task).map(|t| &t.state) else {
            unreachable!()
        };
        assert_eq!(report.outcome, Outcome::Completed);
        assert_eq!(report.summary, "The BRD is written.");
        let log = self.store.log.read_after(None, 10_000).unwrap();
        let calls: Vec<(Lease, &ToolCall, bool)> = log
            .iter()
            .filter_map(|e| match &e.event {
                ProjectEvent::ActionProposed(a) => Some(a),
                _ => None,
            })
            .filter_map(|a| match &a.request {
                Request::Tool { lease, call } => {
                    let carried_out = s.action(a.id).is_some_and(|r| r.error.is_none());
                    Some((*lease, call, carried_out))
                }
                _ => None,
            })
            .collect();
        assert!(
            matches!(
                calls.as_slice(),
                [(d, ToolCall::Report { .. }, true)] if *d == lease
            ),
            "{calls:#?}"
        );
        assert_eq!(self.desk.refusals(), vec![]);

        self.orch.shutdown().await;
        assert_eq!(
            self.provider.unused(),
            0,
            "every scripted reply was asked for"
        );
        assert_eq!(self.provider.proxy_attempts(), Vec::<String>::new());
        assert_eq!(
            std::fs::read_to_string(self.dir.path().join("connections.json")).unwrap(),
            "{}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_code_reports_through_mcp_and_its_last_words_are_the_message() {
    let Some(program) = available::installed("claude") else {
        return;
    };
    let run = Run::start(
        "claude-haiku-5-5",
        true,
        |provider, clock| {
            let mut config = ClaudeCodeConfig::new();
            config.program = program;
            config.base_url = Some(provider.url());
            config.inherit_env = vec!["PATH".into()];
            Arc::new(ClaudeCode::new(config, clock))
        },
        ("ANTHROPIC_API_KEY", "sk-ant-x100-fake-key"),
    )
    .await;
    let task = run
        .brief(|task| {
            vec![
                Reply::Tool {
                    name: "mcp__x100__report".into(),
                    input: json!({
                        "task": task,
                        "outcome": "completed",
                        "summary": "The BRD is written.",
                    }),
                },
                Reply::Text(BRD.into()),
            ]
        })
        .await;
    run.check(task).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_reports_through_mcp_from_exec_and_its_last_words_are_the_message() {
    let Some(run) = codex(true).await else { return };
    let task = run.brief(codex_report).await;
    run.check(task).await;
}

fn codex_report(task: TaskId) -> Vec<Reply> {
    let report = json!({
        "task": task,
        "outcome": "completed",
        "summary": "The BRD is written.",
    });
    vec![
        Reply::Freeform {
            name: "exec".into(),
            input: format!(
                "const r = await tools.mcp__x100__report({report}); text(JSON.stringify(r));"
            ),
        },
        Reply::Text(BRD.into()),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_gets_a_task_comment_during_a_shell_command_before_its_first_x100_call() {
    let Some(run) = codex(false).await else {
        return;
    };
    exercise_live_delivery(run, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_gets_a_builder_message_in_the_running_turn_without_repeating_context() {
    let Some(run) = codex(false).await else {
        return;
    };
    exercise_live_delivery(run, true).await;
}

async fn exercise_live_delivery(run: Run, direct: bool) {
    let started = run.dir.path().join("started");
    let release = run.dir.path().join("release");
    let task = run
        .brief(|task| {
            let command = format!(
                "touch '{}' && while [ ! -f '{}' ]; do sleep 0.05; done",
                started.display(),
                release.display()
            );
            let shell = Reply::Tool {
                name: "exec_command".into(),
                input: json!({"cmd":command, "yield_time_ms": 600000}),
            };
            [shell].into_iter().chain(codex_report(task)).collect()
        })
        .await;
    tokio::time::timeout(PATIENCE, async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Codex started the shell command");
    let lease = run
        .store
        .log
        .with_state(|s| s.agent(run.lead).unwrap().leases[0]);
    let main = run.dir.path().join("fernleaf");
    let git = x100_store::Git::new(main.clone());
    let lead_tree = git.worktree_path(run.lead);
    assert!(lead_tree.exists());
    std::fs::write(main.join("only-on-main"), "unrelated change").unwrap();
    git.commit(&main, "advance main during a shell command")
        .unwrap()
        .unwrap();
    let marker = "BRD-STEER-DURING-SHELL";
    if direct {
        run.orch
            .send_chat(run.project, marker.into(), vec![], None)
            .await
            .unwrap();
    } else {
        run.orch
            .comment(
                run.project,
                x100_core::comment::Target::Task(task),
                marker.into(),
                None,
                None,
            )
            .await
            .unwrap();
    }
    run.until("the steer is given before the shell returns", |s| {
        let a = s.agent(run.lead).unwrap();
        a.inbox.held_by(lease).any(|id| match a.items.get(&id) {
            Some(x100_core::inbox::InboxItem::Comment { .. }) => !direct,
            Some(x100_core::inbox::InboxItem::Message { message }) => {
                direct
                    && s.message(*message)
                        .is_some_and(|m| m.message.body == marker)
            }
            _ => false,
        })
    })
    .await;
    assert_eq!(run.provider.requests().len(), 1);
    assert!(
        !lead_tree.join("only-on-main").exists(),
        "steering must leave the live worktree alone"
    );
    std::fs::write(release, "go").unwrap();
    run.until("the steer is confirmed read and the turn has ended", |s| {
        s.lease(lease)
            .is_some_and(|d| d.state != LeaseState::Running)
    })
    .await;
    let requests = run.provider.requests();
    assert_eq!(requests.len(), 3);
    let initial = "Initial context from x100 (background only)";
    let prefix = requests[0].body["input"].as_array().unwrap();
    for request in &requests {
        let input = request.body["input"].as_array().unwrap();
        assert!(
            input.starts_with(prefix),
            "steering preserves the first request's prefix"
        );
        let roles = |needle: &str| {
            input
                .iter()
                .filter(|i| i.to_string().contains(needle))
                .map(|i| i["role"].as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(roles(initial), vec![Some("user")]);
        assert_eq!(roles("x100:workflow"), vec![Some("developer")]);
    }
    for request in &requests[1..] {
        let input = request.body["input"].to_string();
        assert_eq!(
            input.matches(marker).count(),
            1,
            "one native steer and no duplicate in the tool result"
        );
    }
    let rows = run.store.threads.read_agent(run.lead, None, 1000).unwrap();
    let steers: Vec<_> = rows
        .iter()
        .map(|(_, row)| row)
        .filter(|row| {
            matches!(
                &row.body,
                ItemBody::Input { kind: InputKind::Steer, text, inbox }
                    if text.contains(marker) && inbox.len() == 1
            )
        })
        .collect();
    assert_eq!(steers.len(), 1);
    assert_eq!(steers[0].lease, Some(lease));
    assert_eq!(steers[0].task_id, Some(task));
    assert_eq!(steers[0].turn, Some(1));
    assert_eq!(steers[0].read_state, Some(ReadState::Read));
    assert_eq!(
        run.store.log.with_state(|s| s.lease(lease).unwrap().turns),
        1
    );
    run.check(task).await;
}

async fn codex(serial: bool) -> Option<Run> {
    let program = available::installed("codex")?;
    let run = Run::start(
        "gpt-6-luna",
        serial,
        |provider, clock| {
            let mut config = CodexConfig::new();
            config.program = program;
            config.base_url = format!("{}/v1", provider.url());
            config.inherit_env = vec!["PATH".into()];
            Arc::new(Codex::new(config, clock))
        },
        ("OPENAI_API_KEY", "sk-x100-fake-openai-key"),
    );
    Some(run.await)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_codex_writes_before_a_wait_it_calls_from_exec_is_its_message_while_it_waits() {
    let Some(run) = codex(true).await else { return };
    run.brief(|task| {
        let wait = json!({ "task": task, "progress": { "note": "Writing.", "done": 10 } });
        vec![Reply::Blocks(vec![
            Block::Text("The BRD is on its way.".into()),
            Block::Freeform {
                name: "exec".into(),
                input: format!("text(JSON.stringify(await tools.mcp__x100__wait({wait})));"),
            },
        ])]
    })
    .await;
    run.until("the words before the wait are a message", |s| {
        s.messages().any(|m| {
            m.message.route == x100_core::message::Route::LeadToBuilder
                && m.message.body == "The BRD is on its way."
        })
    })
    .await;
    run.until("the lead waits", |s| {
        s.agent(run.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    let s = run.store.log.state();
    let lease = s.agent(run.lead).unwrap().leases[0];
    assert_eq!(s.lease(lease).unwrap().state, LeaseState::Running);
    assert_eq!(run.desk.refusals(), vec![]);
    run.orch.shutdown().await;
}
