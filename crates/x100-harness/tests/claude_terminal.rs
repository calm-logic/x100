mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::terminal::{Watched, files_under};
use common::*;
use serde_json::json;
use x100_core::effort::Effort;
use x100_core::harness::ProviderFailure;
use x100_core::ledger::CostBasis;
use x100_core::money::Usage;
use x100_core::run::{Failure, View};
use x100_core::time::{FakeClock, Timestamp};
use x100_harness::claude::{ClaudeTerminal, ClaudeTerminalConfig, models};
use x100_harness::terminal::Size;
use x100_harness::testing::{
    FakeProvider, REPLY_CACHE_READ, REPLY_CACHE_WRITE, REPLY_INPUT, REPLY_OUTPUT, Reply,
};
use x100_harness::{
    ConnectionOutput, ConnectionSpec, Decision, Harness, Permissions, TurnEnd, group_is_empty,
};

const MODEL: &str = "claude-haiku-5-5";
const ACCESS: &str = "sk-ant-oat01-x100-dummy-access-token";

struct Setup {
    _dir: tempfile::TempDir,
    work: PathBuf,
    login: PathBuf,
    provider: FakeProvider,
    harness: ClaudeTerminal,
}

async fn setup() -> Option<Setup> {
    setup_on(false).await
}

async fn setup_on(token: bool) -> Option<Setup> {
    setup_with(|config| config.token = token).await
}

async fn setup_with(change: impl FnOnce(&mut ClaudeTerminalConfig)) -> Option<Setup> {
    let program = installed("claude")?;
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let login = dir.path().join("login");
    for d in [&work, &login] {
        std::fs::create_dir(d).unwrap();
    }
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        + 8 * 3600 * 1000;
    let credentials = json!({ "claudeAiOauth": {
        "accessToken": ACCESS, "refreshToken": "sk-ant-ort01-x100-dummy-refresh",
        "expiresAt": expires as u64,
        "scopes": ["user:inference", "user:profile", "user:sessions:claude_code"],
        "subscriptionType": "max",
    }});
    std::fs::write(login.join(".credentials.json"), credentials.to_string()).unwrap();
    let provider = FakeProvider::start().await.unwrap();
    let mut config = ClaudeTerminalConfig::new();
    config.program = program;
    config.base_url = Some(provider.url());
    config.inherit_env = vec!["PATH".into()];
    change(&mut config);
    let clock = FakeClock::new(Timestamp::from_millis(1));
    Some(Setup {
        _dir: dir,
        work,
        login,
        provider,
        harness: ClaudeTerminal::new(config, Arc::new(clock)),
    })
}

impl Setup {
    fn spec(&self, n: u128) -> ConnectionSpec {
        let mut spec = spec(n, &self.work, MODEL, Effort::Low);
        spec.login = Some(x100_harness::LoginPlace::same(&self.login));
        spec.env = vec![
            ("HTTPS_PROXY".into(), self.provider.url()),
            ("HTTP_PROXY".into(), self.provider.url()),
            ("NO_PROXY".into(), "127.0.0.1,localhost".into()),
        ];
        spec
    }

    async fn start(&self, spec: ConnectionSpec) -> Watched {
        let handle = self.harness.start(spec).await.unwrap();
        let other: Vec<_> = handle
            .info()
            .warnings
            .iter()
            .filter(|w| !w.contains("is not the version x100 was tested with"))
            .collect();
        assert!(other.is_empty(), "{other:?}");
        Watched::new(handle)
    }

    fn assert_nothing_left_the_machine(&self) {
        self.assert_only_tried(&["api.anthropic.com:443"]);
    }

    fn assert_only_tried(&self, hosts: &[&str]) {
        let attempts = self.provider.proxy_attempts();
        assert!(
            attempts.iter().all(|a| hosts.contains(&a.as_str())),
            "{attempts:?}"
        );
    }
}

fn spent(outputs: &[ConnectionOutput]) -> Vec<x100_harness::Spent> {
    outputs
        .iter()
        .filter_map(|o| match o {
            ConnectionOutput::Spent(s) => Some(*s),
            ConnectionOutput::Placed {
                parent: None,
                source: Some(source),
                output,
                ..
            } => match &**output {
                ConnectionOutput::Spent(s) => {
                    assert!(source.contains(":usage:"), "{source}");
                    Some(*s)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn claude_in_a_terminal_edits_calls_a_tool_keeps_context_and_replays() {
    let Some(s) = setup().await else { return };
    assert_eq!(s.harness.view(), View::Terminal);
    let file = s.work.join("hello.txt");
    s.provider.reply(Reply::Tool {
        name: "Write".into(),
        input: json!({ "file_path": file, "content": "hello from x100\n" }),
    });
    s.provider.reply(Reply::Tool {
        name: "mcp__x100__ping".into(),
        input: json!({ "msg": "hi" }),
    });
    s.provider.reply(Reply::After(
        1000,
        Box::new(Reply::Text("Done one.".into())),
    ));
    let mut spec = s.spec(1);
    spec.system_prompt = "You are the x100 test agent. START-PACK-MARKER".into();
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut w = s.start(spec).await;
    assert!(w.handle.info().session.is_some());

    w.handle
        .turn("Create hello.txt and ping. FIRST-TURN-MARKER")
        .await
        .unwrap();
    let first = w
        .until(
            |o| matches!(unplaced(o), ConnectionOutput::ToolCall { name, .. } if name == "Write"),
        )
        .await;
    let chunks_at_call = w.chunks.len();
    let mut first = [first, w.until_end().await].concat();
    assert!(
        w.chunks.len() > chunks_at_call,
        "the terminal is followed during the turn, not only at its end"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello from x100\n");
    let calls: Vec<_> = first
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::ToolCall { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(calls, ["Write", "mcp__x100__ping"], "{first:#?}");
    assert!(
        first.iter().any(|o| matches!(unplaced(o), ConnectionOutput::ToolResult { output, is_error: false, .. } if output.contains("pong"))),
        "{first:#?}"
    );
    assert!(
        plain(&first).contains(&ConnectionOutput::Text("Done one.".into())),
        "{first:#?}"
    );
    assert!(
        matches!(first[first.len() - 2], ConnectionOutput::Context(c) if c.window == 1_000_000 && c.used > 0),
        "{first:#?}"
    );
    assert_eq!(
        first.pop(),
        Some(ConnectionOutput::TurnEnded(TurnEnd::Completed))
    );
    let usage = Usage {
        input: 3 * REPLY_INPUT,
        output: 3 * REPLY_OUTPUT,
        cache_read: 3 * REPLY_CACHE_READ,
        cache_write_short: 3 * REPLY_CACHE_WRITE,
        cache_write_long: 0,
    };
    let turn_spent = spent(&first);
    assert_eq!(turn_spent.len(), 3);
    assert_eq!(
        turn_spent.iter().fold(Usage::default(), |mut all, s| {
            all += s.usage;
            all
        }),
        usage
    );
    assert!(turn_spent.iter().all(|s| s.basis == CostBasis::Listed));
    let listed = models()
        .into_iter()
        .find(|m| m.model.0 == MODEL)
        .unwrap()
        .levels[0]
        .1;
    let one = Usage {
        input: REPLY_INPUT,
        output: REPLY_OUTPUT,
        cache_read: REPLY_CACHE_READ,
        cache_write_short: REPLY_CACHE_WRITE,
        cache_write_long: 0,
    };
    let per_request = listed.cost(&one);
    assert!(turn_spent.iter().all(|s| s.cost == per_request));

    let requests = s.provider.requests();
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {ACCESS}").as_str()),
        "the request carries the login Claude Code read itself"
    );
    assert!(
        requests[0].body["system"]
            .to_string()
            .contains("START-PACK-MARKER")
    );
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.authorization.as_deref() == Some("Bearer drv-token-123"))
    );

    w.handle
        .control()
        .resize(Size {
            cols: 100,
            rows: 30,
        })
        .await
        .unwrap();

    s.provider.reply(Reply::Text("Second turn.".into()));
    w.handle
        .turn("What did you do? SECOND-TURN-MARKER")
        .await
        .unwrap();
    let second = w.until_end().await;
    assert!(
        plain(&second).contains(&ConnectionOutput::Text("Second turn.".into())),
        "{second:#?}"
    );
    assert_eq!(
        second.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
    );
    let last = s.provider.requests().last().unwrap().body.to_string();
    for earlier in ["FIRST-TURN-MARKER", "Done one.", "SECOND-TURN-MARKER"] {
        assert!(
            last.contains(earlier),
            "the second turn's request lacks {earlier}"
        );
    }
    w.until_screen_shows("Second turn.").await;
    w.assert_replay_matches().await;
    assert!(w.chunks.iter().any(|c| matches!(
        c.what,
        x100_core::terminal::ChunkKind::Resize {
            cols: 100,
            rows: 30
        }
    )));

    let pgid = w.handle.info().pid;
    w.handle.stop().await;
    while w.next().await.is_some() {}
    eventually("Claude Code's process group to empty", || {
        group_is_empty(pgid)
    })
    .await;
    assert_eq!(s.provider.unused(), 0);
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_runs_on_a_token_with_no_login_and_resumes() {
    let Some(s) = setup_on(true).await else {
        return;
    };
    let reference = "x100-reference-in-place-of-the-token";
    let sessions = s.work.with_file_name("sessions");
    let on_token = |n: u128| {
        let mut spec = s.spec(n);
        spec.login = None;
        spec.session_dir = Some(sessions.clone());
        spec.env
            .push(("CLAUDE_CODE_OAUTH_TOKEN".into(), reference.into()));
        spec
    };
    let before = files_under(&s.login);

    s.provider.reply(Reply::Text("Done one.".into()));
    let mut w = s.start(on_token(1)).await;
    let session = w.handle.info().session.clone().unwrap();
    w.handle.turn("FIRST-TURN-MARKER").await.unwrap();
    let first = w.until_end().await;
    assert!(
        plain(&first).contains(&ConnectionOutput::Text("Done one.".into())),
        "{first:#?}"
    );
    w.handle.stop().await;
    while w.next().await.is_some() {}

    s.provider.reply(Reply::Text("Done two.".into()));
    let mut spec = on_token(2);
    spec.resume = Some(session);
    let mut w = s.start(spec).await;
    w.handle.turn("SECOND-TURN-MARKER").await.unwrap();
    let second = w.until_end().await;
    assert!(
        plain(&second).contains(&ConnectionOutput::Text("Done two.".into())),
        "{second:#?}"
    );
    w.handle.stop().await;

    let requests = s.provider.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {reference}").as_str())
        );
        assert_eq!(request.header("x-api-key"), None);
    }
    assert!(
        requests[1].body.to_string().contains("FIRST-TURN-MARKER"),
        "the second connection resumed the first one's session"
    );
    assert_eq!(files_under(&s.login), before, "the login is not used");
    assert!(!sessions.join(".credentials.json").exists());
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn a_terminal_on_a_token_does_not_start_without_one() {
    let mut config = ClaudeTerminalConfig::new();
    config.token = true;
    let clock = FakeClock::new(Timestamp::from_millis(1));
    let harness = ClaudeTerminal::new(config, Arc::new(clock));
    assert!(
        harness.login_hosts().is_empty(),
        "no host is passed through"
    );
    assert!(harness.login_files().is_empty());
    let key = harness.api_key().unwrap();
    assert_eq!(
        (key.env.as_str(), key.host.as_str()),
        ("CLAUDE_CODE_OAUTH_TOKEN", "api.anthropic.com")
    );
    let dir = tempfile::tempdir().unwrap();
    let refused = harness
        .start(spec(1, dir.path(), MODEL, Effort::Low))
        .await
        .err();
    assert!(
        matches!(refused, Some(x100_harness::StartError::NoLogin)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn claude_in_a_terminal_holds_a_command_for_the_daemon() {
    let Some(s) = setup().await else { return };
    let ran = s.work.join("ran.txt");
    let command = format!("touch {}", ran.display());
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({ "command": command, "description": "touch" }),
    });
    s.provider.reply(Reply::Text("It was held.".into()));
    let mut spec = s.spec(2);
    spec.permissions = Permissions::AskDaemon;
    let mut w = s.start(spec).await;

    w.handle.turn("Touch a file.").await.unwrap();
    let seen = w
        .until(|o| matches!(o, ConnectionOutput::PermissionRequest(_)))
        .await;
    let Some(ConnectionOutput::PermissionRequest(request)) = seen.last().cloned() else {
        unreachable!()
    };
    assert_eq!(request.tool, "Bash");
    assert_eq!(request.input["command"], json!(command));
    w.until_screen_shows("touch").await;
    w.handle
        .control()
        .answer(
            request.id,
            Decision::Deny {
                reason: "held for the builder".into(),
            },
        )
        .await
        .unwrap();
    let rest = w.until_end().await;
    assert_eq!(
        rest.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
        "{rest:#?}"
    );
    assert!(!ran.exists(), "a denied command must not run");
    let last = s.provider.requests().last().unwrap().body.to_string();
    assert!(
        last.contains("held for the builder"),
        "the model is told why"
    );
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_compacts_on_request() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Text("Hello.".into()));
    s.provider.reply(Reply::Text(
        "<analysis>Short.</analysis><summary>We said hello.</summary>".into(),
    ));
    let mut w = s.start(s.spec(3)).await;
    w.handle.turn("Say hello.").await.unwrap();
    w.until_end().await;
    w.handle.control().compact().await.unwrap();
    let compacted = w.until_end().await;
    assert_eq!(
        compacted.last(),
        Some(&ConnectionOutput::Compacted),
        "{compacted:#?}"
    );
    let summary_request = s.provider.requests().last().unwrap().body.to_string();
    assert!(
        summary_request.contains("Say hello."),
        "the summary request carries the history"
    );
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_compacts_within_a_long_turn() {
    compacts_between(6, false, [120_000, 170_000]).await;
}

#[tokio::test]
async fn claude_in_a_terminal_with_a_long_history_compacts_later() {
    compacts_between(7, true, [190_000, 250_000]).await;
}

async fn compacts_between(n: u128, long: bool, [under, over]: [u64; 2]) {
    let Some(s) = setup().await else { return };
    let step = |context: u64, word: &str| {
        Reply::AtContext(
            context,
            Box::new(Reply::Tool {
                name: "Bash".into(),
                input: json!({ "command": format!("echo {word}"), "description": "say a word" }),
            }),
        )
    };
    for reply in [
        step(under, "under"),
        step(over, "over"),
        Reply::Text("<analysis>Long.</analysis><summary>Two words said.</summary>".into()),
        Reply::Text("Done.".into()),
    ] {
        s.provider.reply(reply);
    }
    let mut spec = s.spec(n);
    spec.long_history = long;
    spec.model = x100_core::harness::ModelName("claude-sonnet-5-5".into());
    let mut w = s.start(spec).await;
    w.handle.turn("Say two words.").await.unwrap();
    let turn = w.until_end().await;
    let count = |what: &dyn Fn(&ConnectionOutput) -> bool| {
        turn.iter().filter(|o| what(unplaced(o))).count()
    };
    let calls = count(&|o| matches!(o, ConnectionOutput::ToolCall { .. }));
    let compactions = count(&|o| matches!(o, ConnectionOutput::CompactionBoundary(_)));
    assert_eq!((calls, compactions), (2, 1), "{turn:#?}");
    let after = s.provider.requests().last().unwrap().body.to_string();
    assert!(after.contains("Two words said."), "{after}");
    assert!(!after.contains("echo under"), "{after}");
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_interrupted_mid_command_ends_the_turn() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({ "command": "python3 -c 'import time; time.sleep(300)'", "description": "wait" }),
    });
    let mut w = s.start(s.spec(4)).await;
    w.handle.turn("Wait a while.").await.unwrap();
    w.until(|o| matches!(unplaced(o), ConnectionOutput::ToolCall { .. }))
        .await;
    w.handle.control().interrupt().await.unwrap();
    let rest = w.until_end().await;
    assert_eq!(
        rest.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Interrupted)),
        "{rest:#?}"
    );
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn stopping_claude_in_a_terminal_leaves_nothing_running() {
    let Some(s) = setup().await else { return };
    let pid_file = s.work.join("pid.txt");
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({
            "command": format!("echo $$ > {}; exec sleep 300", pid_file.display()),
            "description": "wait",
            "run_in_background": true,
        }),
    });
    s.provider.reply(Reply::Text("Started.".into()));
    s.provider.reply(Reply::Text("I wait for it.".into()));
    let mut w = s.start(s.spec(5)).await;
    let pgid = w.handle.info().pid;
    w.handle.turn("Start a background job.").await.unwrap();
    w.until(|o| matches!(unplaced(o), ConnectionOutput::ToolResult { .. }))
        .await;
    eventually("the command to start", || read_pid(&pid_file).is_some()).await;
    let sleeper = read_pid(&pid_file).unwrap();
    assert!(process_alive(sleeper));

    w.handle.stop().await;
    eventually("Claude Code's process group to empty", || {
        group_is_empty(pgid)
    })
    .await;
    eventually("the background command to end", || !process_alive(sleeper)).await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_reports_each_provider_error_as_the_right_failure() {
    type Expected = fn(&ProviderFailure) -> bool;
    let cases: [(u16, Expected); 4] = [
        (401, |f| *f == ProviderFailure::KeyRefused),
        (429, |f| matches!(f, ProviderFailure::RateLimited { .. })),
        (500, |f| matches!(f, ProviderFailure::Outage { .. })),
        (529, |f| matches!(f, ProviderFailure::Outage { .. })),
    ];
    for (status, expected) in cases {
        let Some(s) = setup().await else { return };
        for _ in 0..4 {
            s.provider.reply(Reply::Status(status));
        }
        let mut w = s.start(s.spec(6)).await;
        let pgid = w.handle.info().pid;
        w.handle.turn("Say hello.").await.unwrap();
        let seen = w.until_end().await;
        match seen.last() {
            Some(ConnectionOutput::Failed(Failure::Error {
                provider: Some(provider),
                ..
            })) => assert!(expected(provider), "{status}: {provider:?}"),
            other => panic!("{status}: expected a provider failure, got {other:?}"),
        }
        eventually("the failed connection's group to empty", || {
            group_is_empty(pgid)
        })
        .await;
        if status == 401 {
            s.assert_only_tried(&["api.anthropic.com:443", "platform.claude.com:443"]);
        } else {
            s.assert_nothing_left_the_machine();
        }
    }
}

#[tokio::test]
async fn claude_in_a_terminal_loads_nothing_of_the_builders_setup() {
    let Some(s) = setup().await else { return };
    let marker = s.work.join("BUILDER-HOOK-RAN");
    let builder_settings = json!({
        "hooks": { "UserPromptSubmit": [{ "hooks": [{ "type": "command",
            "command": format!("touch {}", marker.display()) }] }] },
        "env": { "BUILDER_ENV": "MARKER-BUILDER-ENV" },
    });
    let files = [
        ("settings.json", builder_settings.to_string()),
        ("CLAUDE.md", "MARKER-BUILDER-CLAUDE-MD\n".into()),
        (
            "skills/bskill/SKILL.md",
            "---\nname: bskill\ndescription: MARKER-BUILDER-SKILL\n---\nbody\n".into(),
        ),
        (
            "agents/bagent.md",
            "---\nname: bagent\ndescription: MARKER-BUILDER-AGENT\n---\nbody\n".into(),
        ),
        (
            "commands/bcmd.md",
            "---\ndescription: MARKER-BUILDER-COMMAND\n---\nbody\n".into(),
        ),
    ];
    for (name, content) in &files {
        let path = s.login.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let before = files_under(&s.login);
    let credentials = std::fs::read(s.login.join(".credentials.json")).unwrap();
    s.provider.reply(Reply::Text("Hello.".into()));
    let mut w = s.start(s.spec(7)).await;
    w.handle.turn("Say hello.").await.unwrap();
    w.until_end().await;
    w.handle.stop().await;

    let request = s.provider.requests()[0].body.to_string();
    let tools: Vec<_> = s.provider.requests()[0].body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(
        !tools.iter().any(|t| t == "AskUserQuestion"),
        "nobody answers a question asked on the terminal: {tools:?}"
    );
    for marker in [
        "MARKER-BUILDER-ENV",
        "MARKER-BUILDER-CLAUDE-MD",
        "MARKER-BUILDER-SKILL",
        "MARKER-BUILDER-AGENT",
        "MARKER-BUILDER-COMMAND",
    ] {
        assert!(
            !request.contains(marker),
            "the builder's {marker} reached the model"
        );
    }
    assert!(!marker.exists(), "the builder's hook ran");
    assert_eq!(
        std::fs::read(s.login.join(".credentials.json")).unwrap(),
        credentials,
        "the login is left as it was"
    );
    let added: Vec<_> = files_under(&s.login)
        .into_iter()
        .filter(|f| !before.contains(f))
        .collect();
    eprintln!("written into the login's directory: {added:#?}");
    for file in &added {
        let top = file
            .components()
            .next()
            .unwrap()
            .as_os_str()
            .to_string_lossy()
            .into_owned();
        assert!(
            [
                "projects",
                "sessions",
                "session-env",
                "file-history",
                "shell-snapshots",
                "backups",
                "history.jsonl",
                "plugins"
            ]
            .contains(&top.as_str()),
            "unexpected file written into the login's directory: {file:?}"
        );
    }
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_keeps_a_tool_call_open_as_long_as_x100_holds_one() {
    let Some(s) = setup().await else { return };
    let seen = s.work.join("mcp-tool-timeout.txt");
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({
            "command": format!(
                "printf '%s %s' \"$MCP_TOOL_TIMEOUT\" \"$CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS\" > {}",
                seen.display()
            ),
            "description": "read the limit",
        }),
    });
    s.provider.reply(Reply::Text("Read.".into()));
    let mut w = s.start(s.spec(8)).await;
    w.handle.turn("Read the limit.").await.unwrap();
    w.until_end().await;
    w.handle.stop().await;
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        format!("{} 0", x100_harness::MCP_TOOL_TIMEOUT_MS)
    );
}

#[tokio::test]
async fn claude_in_a_terminal_keeps_its_prompt_cache_as_long_as_x100_asks() {
    let Some(s) = setup().await else { return };
    for (n, long, ttl) in [(41, false, "5m"), (42, true, "1h")] {
        let seen = s.work.join(format!("cache-{ttl}.txt"));
        s.provider.reply(Reply::Tool {
            name: "Bash".into(),
            input: json!({
                "command": format!(
                    "printf %s \"$CLAUDE_CODE_PROMPT_CACHE_TTL\" > {}",
                    seen.display()
                ),
                "description": "read the lifetime",
            }),
        });
        s.provider.reply(Reply::Text("Read.".into()));
        let mut spec = s.spec(n);
        spec.long_cache = long;
        let mut w = s.start(spec).await;
        w.handle.turn("Read the lifetime.").await.unwrap();
        w.until_end().await;
        w.handle.stop().await;
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), ttl);
    }
}

async fn two_subagents(s: &Setup) {
    use x100_harness::testing::Block;
    let agent = |p: &str| Block::Tool {
        name: "Agent".into(),
        input: json!({ "description": "look around", "prompt": p, "subagent_type": "general-purpose" }),
    };
    s.provider.reply(Reply::Blocks(vec![
        Block::Thinking("PARENT-THOUGHT-SUMMARY".into()),
        Block::RedactedThinking("SEALED-DATA-xyz".into()),
        Block::Text("Spawning two.".into()),
        agent("CHILD-A-PROMPT"),
        agent("CHILD-B-PROMPT"),
    ]));
    s.provider.reply_to_first(
        "CHILD-A-PROMPT",
        Reply::Blocks(vec![
            Block::Thinking("CHILD-A-THOUGHT".into()),
            Block::Tool {
                name: "Bash".into(),
                input: json!({ "command": "echo CHILD-BASH", "description": "echo" }),
            },
            Block::Tool {
                name: "mcp__x100__ping".into(),
                input: json!({"msg":"child A"}),
            },
        ]),
    );
    s.provider.reply_to_first(
        "CHILD-A-PROMPT",
        Reply::Text("child A says ANSWER-A".into()),
    );
    s.provider.reply_to_first(
        "CHILD-B-PROMPT",
        Reply::After(4000, Box::new(Reply::Text("child B says ANSWER-B".into()))),
    );
    s.provider.reply(Reply::Text("Both done.".into()));
    s.provider.reply(Reply::Text("Noted the first.".into()));
    s.provider.reply(Reply::Text("Noted the second.".into()));
}

#[tokio::test]
async fn claude_in_a_terminal_joins_each_subagent_to_the_call_that_spawned_it() {
    use x100_core::thread::{SubEnd, SubEvent};
    let Some(s) = setup().await else { return };
    two_subagents(&s).await;
    let mut spec = s.spec(9);
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut w = s.start(spec).await;
    w.handle.turn("Spawn two helpers.").await.unwrap();
    let mut seen = w.until_end().await;
    let ended = |seen: &[ConnectionOutput]| {
        seen.iter()
            .filter(|o| {
                matches!(
                    placed(o),
                    Some((
                        None,
                        ConnectionOutput::Subagent {
                            event: SubEvent::Ended { .. },
                            ..
                        }
                    ))
                )
            })
            .count()
    };
    while ended(&seen) < 2 {
        seen.push(w.next().await.expect("the connection goes on"));
    }

    let ends: Vec<_> = seen
        .iter()
        .filter(|o| {
            matches!(
                o,
                ConnectionOutput::TurnEnded(_) | ConnectionOutput::Failed(_)
            )
        })
        .collect();
    assert_eq!(
        ends,
        [&ConnectionOutput::TurnEnded(TurnEnd::Completed)],
        "{seen:#?}"
    );
    let turn_spent = spent(&seen);
    assert_eq!(
        turn_spent.iter().map(|s| s.usage.input).sum::<u64>(),
        2 * REPLY_INPUT,
        "only the connection's own two requests are charged"
    );

    let own_calls: Vec<(String, String)> = seen
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::ToolCall { id, name, input } => {
                Some((id.clone(), format!("{name} {}", input["prompt"])))
            }
            _ => None,
        })
        .collect();
    assert_eq!(own_calls.len(), 2, "{own_calls:?}");
    assert!(own_calls.iter().all(|(_, what)| what.starts_with("Agent ")));
    let call_for = |prompt: &str| {
        own_calls
            .iter()
            .find(|(_, what)| what.contains(prompt))
            .map(|(id, _)| id.clone())
            .unwrap()
    };
    let (a, b) = (call_for("CHILD-A-PROMPT"), call_for("CHILD-B-PROMPT"));
    assert_ne!(a, b);

    let under = |call: &str| -> Vec<ConnectionOutput> {
        seen.iter()
            .filter_map(|o| match placed(o) {
                Some((Some(p), inner)) if p == call => Some(inner.clone()),
                _ => None,
            })
            .collect()
    };
    let (of_a, of_b) = (under(&a), under(&b));
    assert!(
        of_a.contains(&ConnectionOutput::Input("CHILD-A-PROMPT".into())),
        "{of_a:#?}"
    );
    assert!(of_a.contains(&ConnectionOutput::Text("child A says ANSWER-A".into())));
    assert!(of_a.contains(&ConnectionOutput::Thinking("CHILD-A-THOUGHT".into())));
    assert!(
        of_a.iter()
            .any(|o| matches!(o, ConnectionOutput::ToolCall { name, .. } if name == "Bash"))
    );
    assert!(
        of_a.iter()
            .any(|o| matches!(o,ConnectionOutput::ToolCall{name,..} if name=="mcp__x100__ping"))
    );
    assert!(of_a.iter().any(|o|matches!(o,ConnectionOutput::ToolResult{output,is_error:false,..} if output.contains("pong"))));
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.authorization.as_deref() == Some("Bearer drv-token-123"))
    );
    assert!(of_a.iter().any(
        |o| matches!(o, ConnectionOutput::ToolResult { output, .. } if output.contains("CHILD-BASH"))
    ));
    assert!(
        of_b.contains(&ConnectionOutput::Input("CHILD-B-PROMPT".into())),
        "{of_b:#?}"
    );
    assert!(of_b.contains(&ConnectionOutput::Text("child B says ANSWER-B".into())));
    assert!(
        !of_b
            .iter()
            .any(|o| matches!(o, ConnectionOutput::ToolCall { .. }))
    );
    let lifecycle = |call: &str| -> Vec<SubEvent> {
        seen.iter()
            .filter_map(|o| match placed(o) {
                Some((None, ConnectionOutput::Subagent { call: c, event })) if c == call => {
                    Some(event.clone())
                }
                _ => None,
            })
            .collect()
    };
    for (call, answer) in [(&a, "child A says ANSWER-A"), (&b, "child B says ANSWER-B")] {
        let events = lifecycle(call);
        assert!(
            matches!(&events[0], SubEvent::Started { kind: Some(k), description: Some(d), .. }
                if k == "general-purpose" && d == "look around"),
            "{events:#?}"
        );
        assert!(
            matches!(events.last(), Some(SubEvent::Ended { how: SubEnd::Completed { summary: Some(t) } }) if t == answer),
            "{events:#?}"
        );
        assert!(
            !events.iter().any(|e| matches!(e, SubEvent::Partial { .. })),
            "{events:#?}"
        );
    }

    assert!(seen.iter().any(|o| matches!(placed(o),
        Some((None, ConnectionOutput::Thinking(t))) if t == "PARENT-THOUGHT-SUMMARY")));
    let everything = format!("{seen:?}");
    for hidden in ["SEALED-DATA-xyz", "signature"] {
        assert!(
            !everything.contains(hidden),
            "{hidden} reached the connection's output"
        );
    }
}

fn placed(o: &ConnectionOutput) -> Option<(Option<String>, &ConnectionOutput)> {
    match o {
        ConnectionOutput::Placed { parent, output, .. } => Some((parent.clone(), output)),
        _ => None,
    }
}

#[tokio::test]
async fn claude_in_a_terminal_waiting_on_a_background_command_ends_the_turn_after_it() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({
            "command": "sleep 3; echo finished",
            "description": "wait",
            "run_in_background": true,
        }),
    });
    s.provider
        .reply(Reply::Text("I wait for the command.".into()));
    s.provider
        .reply(Reply::Text("It ends by itself, so I still wait.".into()));
    s.provider
        .reply(Reply::Text("The command finished.".into()));
    let mut w = s.start(s.spec(10)).await;
    w.handle
        .turn("Run a command in the background.")
        .await
        .unwrap();
    let seen = w.until_end().await;
    let texts: Vec<_> = seen
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [
            "I wait for the command.",
            "It ends by itself, so I still wait.",
            "The command finished.",
        ],
        "{seen:#?}"
    );
    assert_eq!(
        seen.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
    );
    let woken = s.provider.requests().last().unwrap().body.to_string();
    assert!(woken.contains("task-notification"), "{woken}");
    assert_eq!(s.provider.unused(), 0);
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_asked_about_a_server_it_left_running_stops_it_and_ends_the_turn() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({
            "command": "echo $$ > server.pid; exec sleep 600",
            "description": "serve",
            "run_in_background": true,
        }),
    });
    s.provider.reply(Reply::Text("The page works.".into()));
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({ "command": "kill $(cat server.pid)", "description": "stop the server" }),
    });
    s.provider
        .reply(Reply::Text("I stopped the server.".into()));
    s.provider
        .reply(Reply::Text("The server's exit wakes the turn.".into()));
    let mut w = s.start(s.spec(12)).await;
    w.handle.turn("Check the page.").await.unwrap();
    let seen = w.until_end().await;
    assert_eq!(
        seen.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
        "{seen:#?}"
    );
    let asked = s.provider.requests().iter().any(|r| {
        r.body
            .to_string()
            .contains("exec sleep 600\\nYour turn stays open")
    });
    assert!(asked, "{:#?}", s.provider.requests().last().unwrap().body);
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_waiting_on_a_monitor_ends_the_turn_after_its_timeout() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Tool {
        name: "Monitor".into(),
        input: json!({
            "command": "sleep 60",
            "description": "watch",
            "timeout_ms": 3000,
        }),
    });
    s.provider.reply(Reply::Text("I watch the command.".into()));
    s.provider
        .reply(Reply::Text("The watch has a limit, so I wait.".into()));
    s.provider.reply(Reply::Text("The watch ended.".into()));
    let mut w = s.start(s.spec(11)).await;
    w.handle.turn("Watch a command.").await.unwrap();
    let seen = w.until_end().await;
    let texts: Vec<_> = seen
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [
            "I watch the command.",
            "The watch has a limit, so I wait.",
            "The watch ended.",
        ],
        "{seen:#?}"
    );
    assert_eq!(
        seen.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
    );
    assert_eq!(s.provider.unused(), 0);
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn claude_in_a_terminal_reads_a_steer_with_the_result_of_the_call_it_arrived_during() {
    let Some(s) = setup().await else { return };
    let before = s.provider.requests().len();
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({ "command": "sleep 3; echo built", "description": "Build" }),
    });
    s.provider.reply(Reply::Text("Blue it is.".into()));
    let mut w = s.start(s.spec(64)).await;
    w.handle.turn("Build it.").await.unwrap();
    w.until(|o| matches!(unplaced(o), ConnectionOutput::ToolCall { .. }))
        .await;
    w.handle
        .control()
        .steer(1, Vec::new(), "Make it blue.".into())
        .await
        .unwrap();
    let out = w.until_end().await;
    w.handle.stop().await;
    let confirmed = ConnectionOutput::InputConfirmed("Make it blue.".into());
    assert!(out.contains(&confirmed), "{out:#?}");
    let asked = s.provider.requests();
    let read: Vec<bool> = asked[before..]
        .iter()
        .map(|r| r.body["messages"].to_string())
        .filter(|m| m.contains("Build it."))
        .map(|m| m.contains("Make it blue."))
        .collect();
    assert_eq!(read, [false, true], "the model reads it with the result");
}

#[tokio::test]
async fn a_long_command_in_a_terminal_is_answered_at_the_limit_and_its_end_still_told() {
    let limit = std::time::Duration::from_secs(3);
    let Some(s) = setup_with(|config| config.foreground_limit = limit).await else {
        return;
    };
    s.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({
            "command": "sleep 8; echo built",
            "description": "Build",
            "timeout": 600_000,
        }),
    });
    for text in ["It still runs.", "I wait for it.", "It is built."] {
        s.provider.reply(Reply::Text(text.into()));
    }
    let mut w = s.start(s.spec(65)).await;
    w.handle.turn("Build it.").await.unwrap();
    let seen = w.until_end().await;
    w.handle.stop().await;
    let texts: Vec<_> = seen
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["It still runs.", "I wait for it.", "It is built."]);
    let asked = s.provider.requests();
    let last = asked.last().unwrap().body.to_string();
    assert!(last.contains("task-notification"), "{last}");
    let answered = asked
        .iter()
        .map(|r| r.body["messages"].to_string())
        .find(|m| m.contains("tool_result"))
        .unwrap();
    assert!(answered.contains("background"), "{answered}");
    s.assert_nothing_left_the_machine();
}
