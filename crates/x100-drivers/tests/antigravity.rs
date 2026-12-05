//! The real Antigravity (`agy`) binary, driven end to end over ACP against the fake provider on
//! localhost. No request leaves the machine: the Gemini base URL is the fake provider, the key is
//! a dummy, the environment is built from nothing, and the proxy is the fake provider, which
//! refuses and records any attempt to reach another host.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::*;
use serde_json::json;
use x100_core::driver::Failure;
use x100_core::effort::Effort;
use x100_core::harness::ProviderFailure;
use x100_core::ledger::CostBasis;
use x100_core::money::Usage;
use x100_core::time::{FakeClock, Timestamp};
use x100_drivers::antigravity::{Antigravity, AntigravityConfig, models};
use x100_drivers::testing::{FakeProvider, REPLY_CACHE_READ, REPLY_INPUT, REPLY_OUTPUT, Reply};
use x100_drivers::{
    Decision, DriverHandle, DriverOutput, DriverSpec, Harness, Permissions, TurnEnd, group_is_empty,
};

const KEY: &str = "AIza-x100-fake-gemini-key";
const MODEL: &str = "gemini-3.8-flash";

struct Setup {
    _dir: tempfile::TempDir,
    work: PathBuf,
    provider: FakeProvider,
    harness: Antigravity,
}

async fn setup() -> Option<Setup> {
    let program = installed("agy")?;
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let provider = FakeProvider::start().await.unwrap();
    let mut config = AntigravityConfig::new();
    config.program = program;
    config.base_url = Some(provider.url());
    config.inherit_env = vec!["PATH".into()];
    let clock = FakeClock::new(Timestamp::from_millis(1));
    Some(Setup {
        _dir: dir,
        work,
        provider,
        harness: Antigravity::new(config, Arc::new(clock)),
    })
}

impl Setup {
    fn spec(&self, n: u128) -> DriverSpec {
        let mut spec = spec(n, &self.work, MODEL, Effort::Low);
        spec.env = vec![
            ("GEMINI_API_KEY".into(), KEY.into()),
            ("HTTPS_PROXY".into(), self.provider.url()),
            ("HTTP_PROXY".into(), self.provider.url()),
            ("NO_PROXY".into(), "127.0.0.1,localhost".into()),
        ];
        spec
    }

    async fn start(&self, spec: DriverSpec) -> DriverHandle {
        let handle = self.harness.start(spec).await.unwrap();
        let other: Vec<_> = handle
            .info()
            .warnings
            .iter()
            .filter(|w| !w.contains("is not the version x100 was tested with"))
            .collect();
        assert!(other.is_empty(), "{other:?}");
        handle
    }

    fn assert_nothing_left_the_machine(&self) {
        assert_eq!(self.provider.proxy_attempts(), Vec::<String>::new());
    }
}

fn spent(outputs: &[DriverOutput]) -> Vec<x100_drivers::Spent> {
    outputs
        .iter()
        .filter_map(|o| match o {
            DriverOutput::Spent(s) => Some(*s),
            _ => None,
        })
        .collect()
}

fn text_joined(outputs: &[DriverOutput]) -> String {
    outputs
        .iter()
        .filter_map(|o| match o {
            DriverOutput::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn antigravity_exposes_the_parent_run_mcp_to_a_native_child() {
    let Some(s) = setup().await else { return };
    let mut spec = s.spec(1);
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut handle = s.start(spec).await;
    // A subagent type has MCP tools only when its definition asks for them, so the model's own
    // definition decides what a child reaches; x100 cannot grant it through ACP.
    s.provider.reply(Reply::Tool {
        name: "define_subagent".into(),
        input: json!({"Name":"reader","Description":"Reads","SystemPrompt":"Read.","EnableMCPTools":true}),
    });
    s.provider.reply(Reply::Tool {
        name: "invoke_subagent".into(),
        input: json!({"TypeName":"reader","Role":"Test Reader","Prompt":"CHILD-MCP-CHECK"}),
    });
    s.provider.reply(Reply::Text("Parent done".into()));
    s.provider.reply_to_first(
        "CHILD-MCP-CHECK",
        Reply::Tool {
            name: "mcp_x100_ping".into(),
            input: json!({"msg":"child probe","toolSummary":"Ping daemon"}),
        },
    );
    s.provider
        .reply_to_first("CHILD-MCP-CHECK", Reply::Text("Child done".into()));
    handle.turn("Launch the test reader.").await.unwrap();
    let outputs = until_end(&mut handle).await;
    let mut called = false;
    for _ in 0..50 {
        if s.provider.mcp_calls().iter().any(|call| {
            call.method == "tools/call"
                && call.authorization.as_deref() == Some("Bearer drv-token-123")
        }) {
            called = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let feedback: Vec<_> = outputs
        .iter()
        .filter_map(|o| match o {
            DriverOutput::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .collect();
    assert!(called, "child MCP call missing: {feedback:?}");
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn antigravity_edits_a_file_reports_usage_calls_mcp_and_keeps_context() {
    let Some(s) = setup().await else { return };
    let file = s.work.join("hello.txt");
    s.provider.reply(Reply::Tool {
        name: "write_file".into(),
        input: json!({
            "Path": file,
            "Content": "hello from antigravity\n",
            "Overwrite": true,
        }),
    });
    s.provider.reply(Reply::Text("Wrote hello.txt.".into()));

    let mut spec = s.spec(1);
    spec.start_pack = "You are the x100 Antigravity test agent. START-PACK-MARKER".into();
    spec.initial_context = "VOLATILE-INIT-MARKER".into();
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut handle = s.start(spec).await;

    handle
        .turn("Create hello.txt. FIRST-TURN-MARKER")
        .await
        .unwrap();
    let first = until_end(&mut handle).await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "hello from antigravity\n"
    );
    assert!(
        first
            .iter()
            .any(|o| matches!(o, DriverOutput::ToolCall { name, .. } if name == "write_file")),
        "{first:#?}"
    );
    assert!(
        first.iter().any(|o| matches!(
            o,
            DriverOutput::ToolResult {
                is_error: false,
                ..
            }
        )),
        "{first:#?}"
    );
    assert_eq!(text_joined(&first), "Wrote hello.txt.");
    assert_eq!(
        first.last(),
        Some(&DriverOutput::TurnEnded(TurnEnd::Completed))
    );

    // Two model requests, each reporting the fake provider's tokens.
    let usage = Usage {
        input: 2 * REPLY_INPUT,
        output: 2 * REPLY_OUTPUT,
        cache_read: 2 * REPLY_CACHE_READ,
        cache_write_short: 0,
        cache_write_long: 0,
    };
    let turn_spent = spent(&first);
    assert_eq!(turn_spent.len(), 1);
    assert_eq!(turn_spent[0].usage, usage);
    assert_eq!(turn_spent[0].basis, CostBasis::Listed);
    let listed = models()
        .into_iter()
        .find(|m| m.model.0 == MODEL)
        .unwrap()
        .levels[0]
        .1;
    assert_eq!(turn_spent[0].cost, listed.cost(&usage));

    let requests = s.provider.requests();
    assert_eq!(requests[0].header("x-goog-api-key"), Some(KEY));
    assert!(
        requests[0].body["systemInstruction"]
            .to_string()
            .contains("START-PACK-MARKER"),
        "{}",
        requests[0].body["systemInstruction"]
    );
    assert!(
        requests[0].body["contents"]
            .to_string()
            .contains("VOLATILE-INIT-MARKER"),
        "{}",
        requests[0].body["contents"]
    );
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "initialize"
                && c.authorization.as_deref() == Some("Bearer drv-token-123")),
        "{:#?}",
        s.provider.mcp_calls()
    );

    // Discover the exact MCP tool name exposed to the model so the second turn calls it.
    let offered = requests[0].body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| t["functionDeclarations"].as_array().into_iter().flatten())
        .filter_map(|d| d["name"].as_str())
        .collect::<Vec<_>>();
    assert!(offered.contains(&"invoke_subagent"));
    let mcp_tool_name = offered
        .into_iter()
        .find(|name| name.contains("ping"))
        .expect("x100 ping MCP tool is declared to the model")
        .to_owned();

    s.provider.reply(Reply::Tool {
        name: mcp_tool_name,
        input: json!({ "msg": "hi", "toolSummary": "Ping daemon" }),
    });
    s.provider.reply(Reply::Text("Second turn.".into()));
    handle
        .turn("Ping the daemon. SECOND-TURN-MARKER")
        .await
        .unwrap();
    let second = until_end(&mut handle).await;
    assert_eq!(text_joined(&second), "Second turn.");
    assert!(
        second
            .iter()
            .any(|o| matches!(o, DriverOutput::ToolCall { name, .. } if name == "mcp_x100_ping")),
        "{second:#?}"
    );
    assert!(
        second.iter().any(|o| matches!(
            o,
            DriverOutput::ToolResult {
                is_error: false,
                ..
            }
        )),
        "{second:#?}"
    );
    let last = s.provider.requests().last().unwrap().body.to_string();
    for earlier in [
        "FIRST-TURN-MARKER",
        "Wrote hello.txt.",
        "SECOND-TURN-MARKER",
        "pong",
    ] {
        assert!(
            last.contains(earlier),
            "the second turn's request lacks {earlier}"
        );
    }
    assert!(
        s.provider
            .mcp_calls()
            .iter()
            .any(|c| c.method == "tools/call"
                && c.authorization.as_deref() == Some("Bearer drv-token-123"))
    );
    assert!(
        first
            .iter()
            .chain(&second)
            .all(|o| !matches!(o, DriverOutput::PermissionRequest(_)))
    );

    let pgid = handle.info().pid;
    handle.stop().await;
    assert_eq!(next(&mut handle).await, None);
    eventually("Antigravity's process group to empty", || {
        group_is_empty(pgid)
    })
    .await;
    assert_eq!(s.provider.unused(), 0);
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn antigravity_asks_the_daemon_before_a_command_and_a_denial_stops_it() {
    let Some(s) = setup().await else { return };
    let ran = s.work.join("ran.txt");
    s.provider.reply(Reply::Tool {
        name: "run_command".into(),
        input: json!({
            "CommandLine": format!("touch {}", ran.display()),
            "WaitMsBeforeAsync": 5000,
            "toolSummary": "Create ran.txt",
        }),
    });
    // When a tool call is denied, agy ends the turn directly without another model request.
    s.provider.reply(Reply::Tool {
        name: "mcp_x100_ping".into(),
        input: json!({ "msg": "hi", "toolSummary": "Ping daemon" }),
    });
    s.provider.reply(Reply::Text("Pinged.".into()));

    let mut spec = s.spec(2);
    spec.permissions = Permissions::AskDaemon;
    spec.tools = Some(endpoint(&s.provider.mcp_url()));
    let mut handle = s.start(spec).await;

    handle.turn("Touch a file.").await.unwrap();
    let (_, asked) = until(&mut handle, |o| {
        matches!(o, DriverOutput::PermissionRequest(_))
    })
    .await;
    let DriverOutput::PermissionRequest(request) = asked else {
        unreachable!()
    };
    handle
        .control()
        .answer(
            request.id,
            Decision::Deny {
                reason: "held for the builder".into(),
            },
        )
        .await
        .unwrap();
    let rest = until_end(&mut handle).await;
    assert_eq!(
        rest.last(),
        Some(&DriverOutput::TurnEnded(TurnEnd::Completed))
    );
    assert!(!ran.exists(), "a denied command must not run");

    // The daemon's own MCP tools never block on a harness permission prompt.
    handle.turn("Ping the daemon.").await.unwrap();
    let pinged = until_end(&mut handle).await;
    assert!(
        pinged
            .iter()
            .all(|o| !matches!(o, DriverOutput::PermissionRequest(_))),
        "{pinged:#?}"
    );
    assert_eq!(text_joined(&pinged), "Pinged.");

    handle.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn antigravity_compacts_and_resumes_a_session() {
    let Some(s) = setup().await else { return };
    let session_dir = s._dir.path().join("session");

    // First driver runs one turn and compacts.
    s.provider.reply(Reply::Text("Hello from turn one.".into()));
    s.provider.reply(Reply::Text("Summary of turn one.".into()));
    let mut first_spec = s.spec(3);
    first_spec.session_dir = Some(session_dir.clone());
    let mut handle = s.start(first_spec).await;
    let session_id = handle.info().session.clone().expect("session id reported");

    handle.turn("Say hello. RESUME-MARKER").await.unwrap();
    until_end(&mut handle).await;

    handle.control().compact().await.unwrap();
    let compacted = until_end(&mut handle).await;
    assert_eq!(
        compacted.last(),
        Some(&DriverOutput::Compacted),
        "{compacted:#?}"
    );
    handle.stop().await;

    // Second driver resumes the prior session from the shared session_dir.
    s.provider.reply(Reply::Text("Resumed.".into()));
    let mut second_spec = s.spec(4);
    second_spec.session_dir = Some(session_dir);
    second_spec.resume = Some(session_id);
    let mut resumed = s.start(second_spec).await;
    resumed.turn("Continue after resume.").await.unwrap();
    let out = until_end(&mut resumed).await;
    assert_eq!(text_joined(&out), "Resumed.");
    assert_eq!(
        out.last(),
        Some(&DriverOutput::TurnEnded(TurnEnd::Completed))
    );
    resumed.stop().await;
    s.assert_nothing_left_the_machine();
}

#[tokio::test]
async fn antigravity_classifies_provider_failures() {
    let Some(s) = setup().await else { return };
    // 401, 403 and 500 fail promptly without long internal backoff (429 triggers long backoff in
    // agy 1.5.14 and is covered in failure::tests::antigravity_errors_seen_against_the_fake_provider).
    for (n, status, check) in [
        (
            10u128,
            401u16,
            Box::new(|p: &Option<ProviderFailure>| *p == Some(ProviderFailure::KeyRefused))
                as Box<dyn Fn(&Option<ProviderFailure>) -> bool>,
        ),
        (
            11,
            403,
            Box::new(|p| *p == Some(ProviderFailure::KeyRefused)),
        ),
        (
            12,
            500,
            Box::new(|p| matches!(p, Some(ProviderFailure::Outage { .. }))),
        ),
    ] {
        let marker = format!("ERR-CASE-{status}");
        for _ in 0..4 {
            s.provider.reply_for(&marker, Reply::Status(status));
        }
        let mut spec = s.spec(n);
        spec.start_pack = marker;
        let mut handle = s.start(spec).await;
        handle.turn("Trigger error.").await.unwrap();
        let out = until_end(&mut handle).await;
        let failed = out.iter().find_map(|o| match o {
            DriverOutput::Failed(Failure::Error { provider, .. }) => Some(provider),
            _ => None,
        });
        assert!(
            failed.is_some_and(&check),
            "status {status}: unexpected outputs {out:#?}"
        );
        handle.stop().await;
    }
    s.assert_nothing_left_the_machine();
}
