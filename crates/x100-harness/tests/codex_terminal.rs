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
use x100_harness::codex::{CodexTerminal, CodexTerminalConfig, models};
use x100_harness::testing::{FakeProvider, REPLY_CACHE_READ, REPLY_INPUT, REPLY_OUTPUT, Reply};
use x100_harness::{
    ConnectionOutput, ConnectionSpec, Decision, Harness, Permissions, TurnEnd, group_is_empty,
};

const MODEL: &str = "gpt-6-luna";
const KEY: &str = "sk-x100-dummy-login-key";

struct Setup {
    _dir: tempfile::TempDir,
    work: PathBuf,
    login: PathBuf,
    provider: FakeProvider,
    harness: CodexTerminal,
}

async fn setup() -> Option<Setup> {
    let program = installed("codex")?;
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let login = dir.path().join("login");
    for d in [&work, &login] {
        std::fs::create_dir(d).unwrap();
    }
    let auth = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": KEY });
    std::fs::write(login.join("auth.json"), auth.to_string()).unwrap();
    let provider = FakeProvider::start().await.unwrap();
    let mut config = CodexTerminalConfig::new();
    config.program = program;
    config.base_url = Some(format!("{}/v1", provider.url()));
    config.inherit_env = vec!["PATH".into()];
    let clock = FakeClock::new(Timestamp::from_millis(1));
    Some(Setup {
        _dir: dir,
        work,
        login,
        provider,
        harness: CodexTerminal::new(config, Arc::new(clock)),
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
        let attempts = self.provider.proxy_attempts();
        assert!(
            attempts
                .iter()
                .all(|a| a == "raw.githubusercontent.com:443"),
            "{attempts:?}"
        );
    }
}

fn patch(name: &str, line: &str) -> Reply {
    Reply::Freeform {
        name: "apply_patch".into(),
        input: format!("*** Begin Patch\n*** Add File: {name}\n+{line}\n*** End Patch\n"),
    }
}

fn ping() -> Reply {
    Reply::Freeform {
        name: "exec".into(),
        input: "const r = await tools.mcp__x100__ping({ msg: \"hi\" }); text(JSON.stringify(r));"
            .into(),
    }
}

#[tokio::test]
async fn codex_in_a_terminal_edits_calls_a_tool_keeps_context_and_replays() {
    let Some(s) = setup().await else { return };
    assert_eq!(s.harness.view(), View::Terminal);
    s.provider.reply(patch("hello.txt", "hello from x100"));
    s.provider.reply(ping());
    s.provider.reply(Reply::Text("Done one.".into()));
    let mut spec = s.spec(1);
    spec.system_prompt = "You are the x100 test agent. START-PACK-MARKER".into();
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut w = s.start(spec).await;
    assert!(w.handle.info().session.is_some(), "the thread's id");

    w.handle
        .turn("Create hello.txt and ping. FIRST-TURN-MARKER")
        .await
        .unwrap();
    let first = w.until_end().await;
    assert_eq!(
        std::fs::read_to_string(s.work.join("hello.txt")).unwrap(),
        "hello from x100\n"
    );
    assert!(
        first
            .iter()
            .any(|o| matches!(unplaced(o), ConnectionOutput::FileChange { .. })),
        "{first:#?}"
    );
    assert!(
        plain(&first).contains(&ConnectionOutput::Text("Done one.".into())),
        "{first:#?}"
    );
    assert_eq!(
        first.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed))
    );
    let spent: Vec<_> = first
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::Spent(s) => Some(*s),
            _ => None,
        })
        .collect();
    assert_eq!(spent.len(), 1);
    let one = Usage {
        input: REPLY_INPUT,
        output: REPLY_OUTPUT,
        cache_read: REPLY_CACHE_READ,
        cache_write_short: 0,
        cache_write_long: 0,
    };
    assert_eq!(spent[0].usage.output, 3 * one.output, "{spent:?}");
    assert_eq!(spent[0].basis, CostBasis::Listed);
    let listed = models()
        .into_iter()
        .find(|m| m.model.0 == MODEL)
        .unwrap()
        .levels[0]
        .1;
    assert!(spent[0].cost >= listed.cost(&one), "{spent:?}");

    let requests = s.provider.requests();
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {KEY}").as_str()),
        "the request carries the login Codex read itself"
    );
    assert!(requests[0].body.to_string().contains("START-PACK-MARKER"));
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.authorization.as_deref() == Some("Bearer drv-token-123"))
    );

    s.provider.reply(Reply::Text("Second turn.".into()));
    w.handle
        .turn("What did you do? SECOND-TURN-MARKER")
        .await
        .unwrap();
    let second = w.until_end().await;
    assert!(
        second.iter().any(|o| matches!(
            o,
            ConnectionOutput::Placed {
                parent: None,
                streaming: false,
                output,
                ..
            } if **output == ConnectionOutput::Text("Second turn.".into())
        )),
        "{second:#?}"
    );
    let last = s.provider.requests().last().unwrap().body.to_string();
    for earlier in ["FIRST-TURN-MARKER", "Done one.", "SECOND-TURN-MARKER"] {
        assert!(
            last.contains(earlier),
            "the second turn's request lacks {earlier}"
        );
    }
    w.handle
        .control()
        .resize(x100_harness::terminal::Size { cols: 90, rows: 30 })
        .await
        .unwrap();
    w.until_screen_shows("Second turn.").await;
    w.assert_replay_matches().await;

    let pgid = w.handle.info().pid;
    w.handle.stop().await;
    while w.next().await.is_some() {}
    eventually("the app-server's process group to empty", || {
        group_is_empty(pgid)
    })
    .await;
    assert_eq!(s.provider.unused(), 0, "no request beyond the turns'");
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn codex_in_a_terminal_holds_a_command_for_the_daemon() {
    let Some(s) = setup().await else { return };
    let ran = s.work.join("ran.txt");
    let command = format!("touch {}", ran.display());
    s.provider.reply(Reply::Tool {
        name: "exec_command".into(),
        input: json!({ "cmd": command }),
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
    assert_eq!(request.tool, "command");
    w.until_screen_shows("Touch a file.").await;
    let control = w.handle.control();
    assert_eq!(
        control
            .steer(
                2,
                vec![x100_core::id::InboxItemId::from_u128(2)],
                "WRONG-TURN".into()
            )
            .await,
        Err(x100_harness::InputError::NotInTurn)
    );
    control
        .steer(
            1,
            vec![x100_core::id::InboxItemId::from_u128(1)],
            "STEER-WHILE-HELD".into(),
        )
        .await
        .unwrap();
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
    let requests = s.provider.requests();
    let next = requests[1].body["input"].to_string();
    assert!(!next.contains("WRONG-TURN"));
    assert_eq!(next.matches("STEER-WHILE-HELD").count(), 1);
    assert!(rest.iter().any(|out| matches!(unplaced(out),
        ConnectionOutput::InputConfirmed(text) if text.contains("STEER-WHILE-HELD"))));
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn codex_in_a_terminal_compacts_on_request() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Text("Hello.".into()));
    s.provider
        .reply(Reply::Compaction("SUMMARY-OF-HELLO".into()));
    s.provider.reply(Reply::Text("Still here.".into()));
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
    w.handle.turn("Are you there?").await.unwrap();
    w.until_end().await;
    let next = s.provider.requests().last().unwrap().body.to_string();
    assert!(
        next.contains("SUMMARY-OF-HELLO"),
        "the next request carries the compaction"
    );
    w.handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn codex_in_a_terminal_interrupted_mid_command_ends_the_turn() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Tool {
        name: "exec_command".into(),
        input: json!({ "cmd": "sleep 300" }),
    });
    let mut w = s.start(s.spec(4)).await;
    w.handle.turn("Wait a while.").await.unwrap();
    w.until(|o| {
        matches!(
            unplaced(o),
            ConnectionOutput::Command { .. } | ConnectionOutput::ToolCall { .. }
        )
    })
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
async fn stopping_codex_in_a_terminal_leaves_nothing_running() {
    let Some(s) = setup().await else { return };
    let pid_file = s.work.join("pid.txt");
    s.provider.reply(Reply::Tool {
        name: "exec_command".into(),
        input: json!({ "cmd": format!("echo $$ > {}; exec sleep 300", pid_file.display()) }),
    });
    let spawned = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut spec = s.spec(5);
    spec.on_spawn = x100_harness::SpawnHook::new({
        let spawned = Arc::clone(&spawned);
        move |pid| spawned.lock().unwrap().push(pid)
    });
    let mut w = s.start(spec).await;
    let pids = spawned.lock().unwrap().clone();
    assert_eq!(pids.len(), 2, "the app-server and the terminal");
    w.handle.turn("Wait a while.").await.unwrap();
    w.until(|o| {
        matches!(
            unplaced(o),
            ConnectionOutput::Command { .. } | ConnectionOutput::ToolCall { .. }
        )
    })
    .await;
    eventually("the command to start", || read_pid(&pid_file).is_some()).await;
    let sleeper = read_pid(&pid_file).unwrap();
    assert!(process_alive(sleeper));

    w.handle.stop().await;
    for pid in pids {
        eventually("each of the connection's process groups to empty", || {
            group_is_empty(pid)
        })
        .await;
    }
    eventually("the command Codex started to end", || {
        !process_alive(sleeper)
    })
    .await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn codex_in_a_terminal_reports_each_provider_error_as_the_right_failure() {
    type Expected = fn(&ProviderFailure) -> bool;
    let cases: [(u16, Expected); 4] = [
        (401, |f| *f == ProviderFailure::KeyRefused),
        (429, |f| matches!(f, ProviderFailure::RateLimited { .. })),
        (500, |f| matches!(f, ProviderFailure::Outage { .. })),
        (529, |f| matches!(f, ProviderFailure::Outage { .. })),
    ];
    for (status, expected) in cases {
        let Some(s) = setup().await else { return };
        for _ in 0..8 {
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
        eprintln!(
            "{status}: {} requests before failing",
            s.provider.requests().len()
        );
        eventually("the failed connection's group to empty", || {
            group_is_empty(pgid)
        })
        .await;
        s.assert_nothing_left_the_machine();
    }
}

#[tokio::test]
async fn codex_in_a_terminal_loads_nothing_of_the_builders_setup_and_writes_nothing_there() {
    let Some(s) = setup().await else { return };
    let marker = s.work.join("BUILDER-NOTIFY-RAN");
    let builder_config = format!(
        "model = \"gpt-builder\"\n\
         developer_instructions = \"MARKER-BUILDER-DEV\"\n\
         notify = [\"touch\", \"{}\"]\n\
         [mcp_servers.builder]\nurl = \"http://127.0.0.1:9/mcp\"\n",
        marker.display()
    );
    let files = [
        ("config.toml", builder_config),
        ("AGENTS.md", "MARKER-BUILDER-AGENTS\n".to_owned()),
        (
            "skills/bskill/SKILL.md",
            "---\nname: bskill\ndescription: MARKER-BUILDER-SKILL\n---\nbody\n".to_owned(),
        ),
    ];
    for (name, content) in &files {
        let path = s.login.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let before = files_under(&s.login);
    let auth = std::fs::read(s.login.join("auth.json")).unwrap();
    s.provider.reply(Reply::Text("Hello.".into()));
    let mut w = s.start(s.spec(7)).await;
    w.handle.turn("Say hello.").await.unwrap();
    w.until_end().await;
    w.handle.stop().await;

    let request = &s.provider.requests()[0].body;
    assert_eq!(request["model"], MODEL);
    let text = request.to_string();
    for marker in [
        "MARKER-BUILDER-DEV",
        "MARKER-BUILDER-AGENTS",
        "MARKER-BUILDER-SKILL",
    ] {
        assert!(
            !text.contains(marker),
            "the builder's {marker} reached the model"
        );
    }
    assert!(!marker.exists(), "the builder's notify command ran");
    assert_eq!(std::fs::read(s.login.join("auth.json")).unwrap(), auth);
    assert_eq!(
        files_under(&s.login),
        before,
        "nothing is written into the builder's directory"
    );
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn codex_in_a_terminal_keeps_a_tool_call_open_as_long_as_x100_holds_one() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Text("Hello.".into()));
    let mut spec = s.spec(9);
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let config = spec.state.join("codex-home").join("config.toml");
    let mut w = s.start(spec).await;
    w.handle.turn("Say hello.").await.unwrap();
    w.until_end().await;
    let written = std::fs::read_to_string(&config).unwrap();
    w.handle.stop().await;
    let table = written
        .split("\n[")
        .find(|t| t.starts_with("mcp_servers.x100]"))
        .unwrap_or_else(|| panic!("no daemon's tools in {written}"));
    assert!(
        table.contains(&format!(
            "tool_timeout_sec = {}",
            x100_harness::MCP_TOOL_TIMEOUT_MS / 1000
        )),
        "{table}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_with_key_auth_has_no_builtin_image_tool() {
    let Some(s) = setup().await else { return };
    s.provider.reply(Reply::Freeform {
        name: "exec".into(),
        input: r#"if (typeof tools.image_gen__imagegen === "undefined") await tools.mcp__x100__ping({msg:"no image tool"});"#.into(),
    });
    s.provider.reply(Reply::Text("Done.".into()));
    let mut spec = s.spec(1);
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut w = s.start(spec).await;
    w.handle.turn("List the tools available.").await.unwrap();
    w.until_end().await;
    w.handle.stop().await;
    while w.next().await.is_some() {}
    s.assert_nothing_left_the_machine();
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.params["name"] == "ping"
                && c.params["arguments"]["msg"] == "no image tool")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_login_can_reach_the_builtin_image_tool_without_native_subagents() {
    use base64::Engine;
    let Some(s) = setup().await else { return };
    let claims = json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "fixture",
            "chatgpt_plan_type": "plus"
        }
    });
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
    let login = json!({
        "auth_mode":"chatgpt",
        "tokens": {
            "id_token": format!("fixture.{payload}.fixture"),
            "access_token": KEY, "refresh_token": "unused", "account_id": "fixture"
        },
        "last_refresh": "2099-01-01T00:00:00Z"
    });
    std::fs::write(s.login.join("auth.json"), login.to_string()).unwrap();
    s.provider.reply(Reply::Freeform {
        name: "exec".into(),
        input: r#"if (typeof tools.spawn_agent === "undefined" && typeof tools.image_gen__imagegen === "function") await tools.mcp__x100__ping({msg:"image tool ready"});"#.into(),
    });
    s.provider.reply(Reply::Text("Done.".into()));
    let mut spec = s.spec(1);
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut w = s.start(spec).await;
    w.handle.turn("List the tools available.").await.unwrap();
    w.until_end().await;
    w.handle.stop().await;
    while w.next().await.is_some() {}
    s.assert_nothing_left_the_machine();
    let requests = s.provider.requests();
    assert_eq!(requests.len(), 2);
    let first = requests[0].body.to_string();
    assert!(first.contains("image_gen__imagegen"));
    assert!(!first.contains("spawn_agent"));
    for request in requests {
        let body = request.body.to_string();
        assert!(request.body["input"].is_array());
        assert!(!body.contains(r#""name":"spawn_agent""#));
        assert!(!body.contains("collaboration.spawn_agent"));
    }
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.params["name"] == "ping"
                && c.params["arguments"]["msg"] == "image tool ready")
    );
}
