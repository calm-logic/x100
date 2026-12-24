use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tokio::sync::watch;
use x100_client::{Client, Options, TerminalStream};
use x100_core::action::{ActionState, AskMeAbout, Request};
use x100_core::fold::ProjectState;
use x100_core::harness::{HarnessKind, ModelName};
use x100_core::id::{AgentId, HarnessId, ProjectId, RunId};
use x100_core::money::Money;
use x100_core::project::{SettingChange, Settings};
use x100_core::run::Lease;
use x100_core::terminal::{Chunk, TermPos};
use x100_core::time::Timestamp;
use x100_harness::testing::FakeProvider;
use x100_proto::{CreateProject, ReadTerminal};

use super::{DaemonProc, STARTUP, WAIT};

pub const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Claude,
    Codex,
}

impl Program {
    pub fn kind(self) -> HarnessKind {
        match self {
            Program::Claude => HarnessKind::ClaudeCodeTerminal,
            Program::Codex => HarnessKind::CodexTerminal,
        }
    }

    pub fn model(self) -> &'static str {
        match self {
            Program::Claude => "claude-haiku-5-5",
            Program::Codex => "gpt-6-luna",
        }
    }
}

pub const PROVIDER_HOST: &str = "provider.x100.test";

pub struct Real {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub provider: FakeProvider,
    pub daemon: DaemonProc,
    pub client: Client,
    program: Program,
    env: Vec<(String, String)>,
}

fn write_logins(claude: &std::path::Path, codex: &std::path::Path, antigravity: &std::path::Path) {
    std::fs::create_dir_all(claude).unwrap();
    std::fs::create_dir_all(codex).unwrap();
    std::fs::create_dir_all(antigravity).unwrap();
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 8 * 3600 * 1000;
    let credentials = json!({ "claudeAiOauth": {
        "accessToken": "sk-ant-oat01-x100-dummy-access-token",
        "refreshToken": "sk-ant-ort01-x100-dummy-refresh",
        "expiresAt": expires,
        "scopes": ["user:inference", "user:profile", "user:sessions:claude_code"],
        "subscriptionType": "max",
    }});
    std::fs::write(claude.join(".credentials.json"), credentials.to_string()).unwrap();
    let auth = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "sk-x100-fake-openai-key" });
    std::fs::write(codex.join("auth.json"), auth.to_string()).unwrap();
    std::fs::write(antigravity.join("antigravity-oauth-token"), "dummy-token").unwrap();
}

pub fn now() -> Timestamp {
    Timestamp::from_millis(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
    )
}

const CLAUDE_LOGIN: &str = "Claude Code keeps its login in the macOS Keychain, which no \
     sandboxed agent can read, and no login file is shown in a Seatbelt sandbox";

impl Real {
    pub async fn start(program: Program) -> Option<Real> {
        let name = match program {
            Program::Claude => "claude",
            Program::Codex => "codex",
        };
        if program == Program::Claude && super::available::not_possible_on_macos(CLAUDE_LOGIN) {
            return None;
        }
        super::available::installed(name)?;
        if super::available::skip_without_sandbox() {
            return None;
        }
        Some(Real::open(program).await)
    }

    pub async fn open(program: Program) -> Real {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let data = dir.path().join("data");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let (claude, codex, antigravity) = (
            dir.path().join("claude-login"),
            dir.path().join("codex-login"),
            dir.path().join("antigravity-login"),
        );
        write_logins(&claude, &codex, &antigravity);
        let provider = FakeProvider::start().await.unwrap();
        let text = |p: &PathBuf| p.display().to_string();
        let port = provider.url().rsplit(':').next().unwrap().to_owned();
        let base = format!("http://{PROVIDER_HOST}:{port}");
        let mut env: Vec<(String, String)> = vec![
            ("PATH".into(), std::env::var("PATH").unwrap()),
            ("HOME".into(), text(&home)),
            ("LANG".into(), "C.UTF-8".into()),
            ("X100_CLAUDE_LOGIN".into(), text(&claude)),
            ("X100_CODEX_LOGIN".into(), text(&codex)),
            ("X100_ANTIGRAVITY_LOGIN".into(), text(&antigravity)),
            ("ANTHROPIC_BASE_URL".into(), base.clone()),
            ("OPENAI_BASE_URL".into(), format!("{base}/v1")),
            ("GOOGLE_GEMINI_BASE_URL".into(), base),
            (
                x100d::PROXY_RESOLVE_ENV.into(),
                format!("{PROVIDER_HOST}=127.0.0.1"),
            ),
        ];
        env.extend(std::env::var(x100d::SANDBOX_ENV).map(|kind| (x100d::SANDBOX_ENV.into(), kind)));
        let daemon = DaemonProc::spawn_in(args(&data), &env);
        let client = connect(&data).await;
        Real {
            dir,
            data,
            provider,
            daemon,
            client,
            program,
            env,
        }
    }

    pub async fn another_client(&self) -> Client {
        connect(&self.data).await
    }

    pub async fn restart(&mut self) {
        self.daemon = DaemonProc::spawn_in(args(&self.data), &self.env);
        self.client = connect(&self.data).await;
    }

    pub async fn restart_with(&mut self, key: &str, value: String) {
        self.daemon.terminate();
        for (k, v) in &mut self.env {
            if k == key {
                *v = value.clone();
            }
        }
        self.restart().await;
    }

    pub fn harness(&self) -> HarnessId {
        let kind = self.program.kind();
        self.client
            .with_state(|s| s.daemon.harnesses().find(|h| h.kind == kind).map(|h| h.id))
            .expect("the terminal harness is registered")
    }

    pub async fn project(&self) -> ProjectId {
        self.client
            .request(x100_proto::SetDaemonSetting {
                setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(1),
            })
            .await
            .unwrap();
        let settings = Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(5),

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
            allowed: Default::default(),
        };
        let project = self
            .client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Todo app".into(),
                },
                settings: Some(settings),
            })
            .await
            .expect("the project is created")
            .project;
        self.client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .unwrap();
        super::commit_files(
            &self.projects_root().join("todo-app"),
            &[("specs/todo.md", TODO_SPEC)],
            "The spec",
        );
        project
    }

    pub async fn say(&self, project: ProjectId, body: &str) {
        self.client
            .send_chat_with(
                project,
                body,
                vec![],
                None,
                Some(x100_core::message::ChatPick {
                    model: Some(ModelName(self.program.model().into())),
                    effort: None,
                    fix_subagents: false,
                }),
            )
            .await
            .unwrap();
    }

    pub async fn allow(&self, project: ProjectId) {
        let allow = SettingChange::Allow {
            harness: self.harness(),
            allowed: true,
        };
        self.client.change_setting(project, allow).await.unwrap();
    }

    pub async fn until<T>(&self, what: &str, f: impl Fn(&ProjectState) -> Option<T>) -> T {
        let project = self
            .client
            .with_state(|s| s.projects.keys().next().copied());
        let project = project.expect("a project");
        self.client
            .wait_for(PATIENCE, |s| f(s.projects.get(&project)?))
            .await
            .unwrap_or_else(|_| {
                let leases: Vec<_> = self
                    .client
                    .project(project)
                    .map(|p| p.leases().map(|d| d.state.clone()).collect())
                    .unwrap_or_default();
                panic!(
                    "timed out waiting until {what}; the model was asked {} times; connections: \
                     {leases:?}",
                    self.provider.requests().len()
                )
            })
    }

    pub fn projects_root(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    pub fn lead(&self, project: ProjectId) -> AgentId {
        self.client
            .project(project)
            .and_then(|p| Some(p.project()?.lead))
            .expect("the project is set up with a project lead")
    }

    pub fn assert_nothing_else_left_the_machine(&self, project: ProjectId) {
        let s = self.client.project(project).unwrap();
        let egress: Vec<(String, bool)> = s
            .actions()
            .filter_map(|a| match &a.action.request {
                Request::Egress { host, .. } => {
                    let refused = a.state == ActionState::Failed;
                    Some((host.clone(), refused))
                }
                _ => None,
            })
            .collect();
        assert!(
            egress.iter().any(|(h, _)| h == PROVIDER_HOST),
            "the provider was reached through the proxy: {egress:?}"
        );
        assert!(
            egress
                .iter()
                .all(|(h, refused)| h == PROVIDER_HOST || *refused),
            "{egress:?}"
        );
        assert!(self.provider.proxy_attempts().is_empty());
    }
}

fn args(data: &std::path::Path) -> Vec<std::ffi::OsString> {
    let root = data
        .parent()
        .expect("the test's directory")
        .join("projects");
    vec![
        "--data-dir".into(),
        data.into(),
        "--projects-root".into(),
        root.into(),
    ]
}

async fn connect(data: &std::path::Path) -> Client {
    let mut options = Options::new(data.join("x100d.sock"), "test");
    options.startup_timeout = STARTUP;
    Client::connect(options).await.expect("the daemon answers")
}

pub async fn read_all(client: &Client, project: ProjectId, lease: Lease) -> Vec<(TermPos, Chunk)> {
    read_terminal(client, project, lease.run, Some(lease.generation)).await
}

pub async fn read_latest(client: &Client, project: ProjectId, run: RunId) -> Vec<(TermPos, Chunk)> {
    read_terminal(client, project, run, None).await
}

async fn read_terminal(
    client: &Client,
    project: ProjectId,
    run: RunId,
    generation: Option<u32>,
) -> Vec<(TermPos, Chunk)> {
    let mut out: Vec<(TermPos, Chunk)> = Vec::new();
    loop {
        let after = out.last().map(|(p, _)| *p);
        let page = client
            .request(ReadTerminal {
                project,
                run,
                generation,
                after,
                limit: 1000,
            })
            .await
            .unwrap();
        if page.chunks.is_empty() {
            return out;
        }
        out.extend(page.chunks.into_iter().map(|c| (c.position, c.chunk)));
    }
}

pub struct Watch {
    seen: Arc<Mutex<Vec<(TermPos, Chunk, Timestamp)>>>,
    count: watch::Receiver<usize>,
    task: tokio::task::JoinHandle<()>,
}

impl Watch {
    pub fn new(mut stream: TerminalStream) -> Watch {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (tx, count) = watch::channel(0);
        let into = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            while let Some((position, chunk)) = stream.next().await {
                let mut seen = into.lock().unwrap();
                seen.push((position, chunk, now()));
                let _ = tx.send(seen.len());
            }
        });
        Watch { seen, count, task }
    }

    pub async fn until(&mut self, n: usize) {
        let reached = tokio::time::timeout(PATIENCE, self.count.wait_for(|c| *c >= n)).await;
        assert!(
            matches!(reached, Ok(Ok(_))),
            "only {} of {n} chunks arrived",
            self.seen.lock().unwrap().len()
        );
    }

    pub fn seen(&self) -> Vec<(TermPos, Chunk, Timestamp)> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub const TODO_SPEC: &str = "# Todo\n\n## Todo app\nManage tasks in the browser.\n";
pub const TODO_LINK: &str = "specs/todo.md#todo-app";
