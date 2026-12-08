mod common;

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{TestAppContext, prelude::*};
use serde_json::json;
use x100_app::session::Session;
use x100_app::team::ThreadPane;
use x100_app::term::{Size, screen_text};
use x100_client::{Client, Options};
use x100_core::action::AskMeAbout;
use x100_core::agent::{AgentState, Waiting};
use x100_core::harness::HarnessKind;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::project::{SettingChange, Settings};
use x100_core::run::{Lease, LeaseState};
use x100_core::settings::DaemonSetting;
use x100_core::task::TaskState;
use x100_core::terminal::{Chunk, ChunkKind, TermPos};
use x100_harness::testing::{FakeProvider, Reply};
use x100_proto::{CreateProject, ReadTerminal, SetDaemonSetting};

const PATIENCE: Duration = Duration::from_secs(120);

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn dummy_login(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).unwrap();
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
    std::fs::write(dir.join(".credentials.json"), credentials.to_string()).unwrap();
}

fn bare_replay(chunks: &[(TermPos, Chunk)]) -> Vec<String> {
    let size = |cols: u16, rows: u16| Size {
        cols: cols.into(),
        rows: rows.into(),
    };
    let ChunkKind::Resize { cols, rows } = chunks[0].1.what else {
        panic!("a terminal starts with its size");
    };
    let mut term = Term::new(Config::default(), &size(cols, rows), VoidListener);
    let mut parser: Processor = Processor::new();
    for (_, chunk) in chunks {
        match &chunk.what {
            ChunkKind::Resize { cols, rows } => term.resize(size(*cols, *rows)),
            ChunkKind::Output { bytes } => parser.advance(&mut term, &bytes.0),
        }
    }
    screen_text(&term)
}

async fn read_all(client: &Client, project: ProjectId, lease: Lease) -> Vec<(TermPos, Chunk)> {
    let mut out: Vec<(TermPos, Chunk)> = Vec::new();
    loop {
        let after = out.last().map(|(p, _)| *p);
        let page = client
            .request(ReadTerminal {
                project,
                run: lease.run,
                generation: Some(lease.generation),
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

#[test]
fn the_leads_view_shows_its_terminal_connections_screen_as_recorded() {
    if common::available::installed("claude").is_none() || common::available::skip_without_sandbox()
    {
        return;
    }
    let mut cx = TestAppContext::single();
    cx.update(x100_app::init);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (data, home, login) = (
        dir.path().join("data"),
        dir.path().join("home"),
        dir.path().join("claude-login"),
    );
    std::fs::create_dir_all(&home).unwrap();
    dummy_login(&login);
    let provider = rt.block_on(FakeProvider::start()).unwrap();
    let child = Command::new(common::binary("x100d"))
        .arg("--data-dir")
        .arg(&data)
        .arg("--projects-root")
        .arg(dir.path().join("projects"))
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", &home)
        .env("LANG", "C.UTF-8")
        .env("X100_CLAUDE_LOGIN", &login)
        .env("X100_CODEX_LOGIN", dir.path().join("no-codex-login"))
        .env("ANTHROPIC_BASE_URL", common::fake_base(&provider))
        .env("X100_PROXY_RESOLVE", common::FAKE_RESOLVE)
        .env("X100_NO_KEYCHAIN", "1")
        .env("X100_DOCKER", "/nonexistent/x100-test/docker")
        .env("X100_GH", "/nonexistent/x100-test/gh")
        .env("X100_GLAB", "/nonexistent/x100-test/glab")
        .stdin(Stdio::null())
        .spawn()
        .expect("x100d starts");
    let mut daemon = Daemon(child);
    let mut options = Options::new(data.join("x100d.sock"), "test");
    options.startup_timeout = PATIENCE;
    let client = rt.block_on(Client::connect(options)).unwrap();

    let (project, lead, lease) = rt.block_on(async {
        client
            .request(SetDaemonSetting {
                setting: DaemonSetting::TurnsWithoutProgress(1),
            })
            .await
            .unwrap();
        let settings = Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(5),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            specs: true,
            spec_dir: "specs".into(),
            after_merge: None,
            reflection: Default::default(),
            allowed: Default::default(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings),
            })
            .await
            .unwrap()
            .project;
        client
            .send_chat(
                project,
                "Write the BRD for a todo app, then report.",
                vec![],
                None,
            )
            .await
            .unwrap();
        let lead = client
            .wait_for(PATIENCE, |s| {
                let p = s.projects.get(&project)?;
                let lead = p.project()?.lead;
                matches!(
                    p.agent(lead)?.state,
                    AgentState::Waiting(Waiting::ForRoom(_))
                )
                .then_some(lead)
            })
            .await
            .unwrap();
        for (name, input) in [
            ("write_spec", json!({"spec":"brd","status":"draft","body":"# Todo app\n## Request\nBuild a todo app."})),
            ("raise_task", json!({"title":"Todo app","ask":"Write the BRD for a todo app, then report.","attachments":[],"serves":{"spec":"brd","section":"Request"}})),
            ("start_task", json!({"task":"{{last:\"task\":\"}}"})),
        ] {
            provider.reply(Reply::Tool {name: format!("mcp__x100__{name}"), input});
        }
        let harness = client
            .with_state(|s| {
                let terminal = HarnessKind::ClaudeCodeTerminal;
                s.daemon
                    .harnesses()
                    .find(|h| h.kind == terminal)
                    .map(|h| h.id)
            })
            .expect("Claude Code's terminal harness is registered");
        let allow = SettingChange::Allow {
            harness,
            allowed: true,
        };
        client.change_setting(project, allow).await.unwrap();
        let task = client
            .wait_for(PATIENCE, |s| {
                s.projects.get(&project)?.tasks().next().map(|t| t.task.id)
            })
            .await
            .unwrap();
        for reply in [
            Reply::Tool {
                name: "mcp__x100__write_spec".into(),
                input: json!({ "spec": "brd", "status": "draft", "body": "# Todo\n" }),
            },
            Reply::Tool {
                name: "mcp__x100__report".into(),
                input: json!({ "task": task, "outcome": "completed", "summary": "Done.", "coverage": [{"requirement":"Write the BRD","spec":"BRD: Request","met":true,"how":"Read the saved BRD."}] }),
            },
            Reply::Text("The BRD is written.".into()),
        ] {
            provider.reply(reply);
        }
        let lease = client
            .wait_for(PATIENCE, |s| {
                let p = s.projects.get(&project)?;
                let done = matches!(p.task(task)?.state, TaskState::Done(..));
                let lease = *p.agent(lead)?.leases.last()?;
                (done && p.lease(lease)?.state == LeaseState::Warm).then_some(lease)
            })
            .await
            .unwrap();
        (project, lead, lease)
    });

    let session_client = client.clone();
    let (pane, vcx) = cx.add_window_view(move |_, cx| {
        let session =
            cx.new(|cx| Session::with_notifier(session_client, std::sync::Arc::new(|_, _| {}), cx));
        ThreadPane::new(session, project, lead, cx)
    });
    let mut vcx = vcx.clone();
    let until = Instant::now() + PATIENCE;
    let (shown, want) = loop {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        if !vcx.read(|cx| pane.read(cx).raw_on()) {
            pane.update(&mut vcx, |p, cx| p.set_raw(true, cx));
        }
        let shown = vcx.read(|cx| pane.read(cx).raw_shown(cx));
        let chunks = rt.block_on(read_all(&client, project, lease));
        let want = bare_replay(&chunks);
        if let Some(shown) = shown.filter(|s| s.lease == lease && s.screen == want) {
            break (shown, want);
        }
        assert!(
            Instant::now() < until,
            "the project lead's view never showed its connection's screen"
        );
    };
    assert_eq!(shown.lease, lease);
    assert!(want.iter().any(|line| !line.trim().is_empty()), "{want:#?}");
    let painted = &shown.painted;
    assert!(painted.len() < want.len(), "{painted:#?}");
    assert_eq!(painted[..], want[..painted.len()]);
    assert!(
        !painted.iter().any(|l| l.contains("bypass permissions")),
        "{painted:#?}"
    );
    assert!(
        want[painted.len()..].iter().any(|l| l.starts_with('❯')),
        "the prompt is among the rows left out: {want:#?}"
    );
    let attempts = provider.proxy_attempts();
    assert!(
        attempts.iter().all(|a| a == "api.anthropic.com:443"),
        "{attempts:?}"
    );
    nix_terminate(&mut daemon);
    drop(rt);
}

fn nix_terminate(daemon: &mut Daemon) {
    let pid = daemon.0.id().to_string();
    let status = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(status.success());
    let exited = daemon.0.wait().unwrap();
    assert!(exited.success(), "the daemon exited with {exited}");
}
