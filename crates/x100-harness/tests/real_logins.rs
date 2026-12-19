mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::terminal::Watched;
use common::*;
use x100_core::effort::Effort;
use x100_core::time::{FakeClock, Timestamp};
use x100_harness::claude::{ClaudeTerminal, ClaudeTerminalConfig};
use x100_harness::codex::{CodexTerminal, CodexTerminalConfig};
use x100_harness::{ConnectionOutput, Harness, TurnEnd, group_is_empty};

const EDIT: &str = "Create a file named hello.txt in the current directory containing exactly one \
                    line: hello from x100. Then reply with the single word DONE.";
const RECALL: &str =
    "What is the name of the file you just created? Reply with the file name only.";

fn opted_in(dir: &str) -> PathBuf {
    available::opted_in("X100_REAL_LOGINS", "runs on the builder's own login");
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is set"));
    let login = home.join(dir);
    assert!(login.is_dir(), "no login directory at {}", login.display());
    login
}

type Usage = fn(&std::path::Path) -> std::pin::Pin<Box<dyn std::future::Future<Output = String>>>;

async fn edit_and_recall(
    harness: &dyn Harness,
    model: &str,
    login: PathBuf,
    state: &std::path::Path,
    usage: Usage,
) {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut spec = spec(1, &work, model, Effort::Low);
    spec.state =
        state.join(x100_core::run::Lease::first(x100_core::id::RunId::from_u128(1)).to_string());
    spec.login = Some(x100_harness::LoginPlace::same(login));
    let handle = match harness.start(spec).await {
        Ok(handle) => handle,
        Err(e) => panic!("the connection did not start: {e}"),
    };
    eprintln!("started: {:?}", handle.info());
    let mut w = Watched::new(handle);

    w.handle.turn(EDIT).await.unwrap();
    let first = w.until_end().await;
    eprintln!("first turn: {first:#?}\nscreen:\n{}", w.replay());
    assert_eq!(
        first.last(),
        Some(&ConnectionOutput::TurnEnded(TurnEnd::Completed)),
        "{first:#?}"
    );
    let written = std::fs::read_to_string(work.join("hello.txt")).unwrap();
    assert_eq!(written.trim(), "hello from x100");

    w.handle.turn(RECALL).await.unwrap();
    let second = w.until_end().await;
    eprintln!("second turn: {second:#?}\nscreen:\n{}", w.replay());
    let said: String = second
        .iter()
        .filter_map(|o| match o {
            ConnectionOutput::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        said.contains("hello.txt"),
        "the second turn lost the first: {second:#?}"
    );
    w.assert_replay_matches().await;
    let lease =
        state.join(x100_core::run::Lease::first(x100_core::id::RunId::from_u128(1)).to_string());
    eprintln!("usage as the login reports it: {}", usage(&lease).await);
    let warnings: Vec<_> = first
        .iter()
        .chain(&second)
        .filter(|o| matches!(o, ConnectionOutput::Warning(_)))
        .collect();
    eprintln!("warnings: {warnings:?}");

    let pgid = w.handle.info().pid;
    w.handle.stop().await;
    while w.next().await.is_some() {}
    eventually("the process group to empty", || group_is_empty(pgid)).await;
}

#[tokio::test]
#[ignore = "runs on the builder's own Claude login; see the module docs"]
async fn claude_in_a_terminal_on_the_builders_login() {
    let login = opted_in(".claude");
    let program = installed("claude").expect("claude must be installed for this test");
    let state = tempfile::tempdir().unwrap();
    let mut config = ClaudeTerminalConfig::new();
    config.program = program;
    let harness = ClaudeTerminal::new(config, Arc::new(FakeClock::new(Timestamp::from_millis(1))));
    edit_and_recall(&harness, "claude-haiku-5-5", login, state.path(), |lease| {
        let path = lease.join("x100/status.json");
        Box::pin(async move {
            let status: serde_json::Value = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            format!("rate_limits {}", status["rate_limits"])
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "runs on the builder's own Codex login; see the module docs"]
async fn codex_in_a_terminal_on_the_builders_login() {
    let login = opted_in(".codex");
    let program = installed("codex").expect("codex must be installed for this test");
    let state = tempfile::tempdir().unwrap();
    let mut config = CodexTerminalConfig::new();
    config.program = program;
    let harness = CodexTerminal::new(config, Arc::new(FakeClock::new(Timestamp::from_millis(1))));
    edit_and_recall(&harness, "gpt-6-luna", login, state.path(), |lease| {
        let socket = lease.join("socket/app.sock");
        Box::pin(async move { read_codex_limits(&socket).await })
    })
    .await;
}

async fn read_codex_limits(socket: &std::path::Path) -> String {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let real = std::fs::canonicalize(socket).unwrap();
    let stream = tokio::net::UnixStream::connect(real).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::client_async("ws://localhost/", stream)
        .await
        .unwrap();
    let send = |v: serde_json::Value| Message::text(v.to_string());
    ws.send(send(serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "clientInfo": { "name": "x100-test", "title": null, "version": "0" }, "capabilities": null } })))
        .await
        .unwrap();
    ws.send(send(
        serde_json::json!({ "jsonrpc": "2.0", "method": "initialized" }),
    ))
    .await
    .unwrap();
    ws.send(send(
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "account/rateLimits/read",
        "params": { "excludeResetCreditDetails": true } }),
    ))
    .await
    .unwrap();
    while let Some(Ok(frame)) = ws.next().await {
        if let Message::Text(text) = frame {
            let message: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
            if message["id"] == 2 {
                return message.to_string();
            }
        }
    }
    "no answer".into()
}

fn script_calls(outputs: &[ConnectionOutput]) -> Vec<String> {
    outputs
        .iter()
        .filter_map(|o| match unplaced(o) {
            ConnectionOutput::ToolCall { id, name, .. } if id.starts_with("repl_") => {
                Some(name.clone())
            }
            _ => None,
        })
        .collect()
}

fn script_was_run(outputs: &[ConnectionOutput]) -> bool {
    outputs
        .iter()
        .any(|o| matches!(unplaced(o), ConnectionOutput::ToolCall { name, .. } if name == "REPL"))
}

#[tokio::test]
#[ignore = "runs on the builder's own Claude login; see the module docs"]
async fn claude_in_a_terminal_in_code_mode_runs_a_script_of_calls_and_stays_in_code_mode_on_resume()
{
    let login = opted_in(".claude").canonicalize().unwrap();
    let program = installed("claude").expect("claude must be installed for this test");
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("a.txt"), "alpha\n").unwrap();
    std::fs::write(work.join("b.txt"), "beta\n").unwrap();
    let mut config = ClaudeTerminalConfig::new();
    config.program = program;
    config.inherit_env.extend(
        [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NODE_EXTRA_CA_CERTS",
            "SSL_CERT_FILE",
        ]
        .map(String::from),
    );
    let harness = ClaudeTerminal::new(config, Arc::new(FakeClock::new(Timestamp::from_millis(1))));
    let start = |n: u128, resume: Option<String>| {
        let mut spec = spec(n, &work, "claude-sonnet-5-5", Effort::Low);
        spec.login = Some(x100_harness::LoginPlace::same(&login));
        spec.code_mode = true;
        spec.resume = resume;
        spec
    };

    let handle = harness.start(start(1, None)).await.unwrap();
    let session = handle.info().session.clone().unwrap();
    let mut w = Watched::new(handle);
    w.handle
        .turn(
            "Use the REPL tool exactly once, with one script that runs `cat a.txt` in the shell \
             and reads b.txt with the Read tool. Then reply with one short sentence.",
        )
        .await
        .unwrap();
    let first = w.until_end().await;
    assert!(script_was_run(&first), "{first:#?}");
    let inner = script_calls(&first);
    assert!(
        inner.contains(&"Bash".to_owned()) && inner.contains(&"Read".to_owned()),
        "{inner:?}"
    );
    let charged: Vec<_> = first
        .iter()
        .filter_map(|o| match o {
            ConnectionOutput::Placed { output, source, .. } => match &**output {
                ConnectionOutput::Spent(spent) => Some((source.clone(), spent.usage)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(charged.len() >= 2, "{charged:#?}");
    assert!(
        charged.iter().all(|(_, usage)| usage.output > 0),
        "a synthetic row was charged: {charged:#?}"
    );
    w.handle.stop().await;
    while w.next().await.is_some() {}

    let handle = harness.start(start(2, Some(session))).await.unwrap();
    let mut w = Watched::new(handle);
    w.handle
        .turn(
            "Use the REPL tool exactly once, with one script that runs `echo again` in the \
             shell. Then reply with one short sentence.",
        )
        .await
        .unwrap();
    let second = w.until_end().await;
    assert!(
        script_was_run(&second),
        "the resumed session left Code Mode: {second:#?}"
    );
    assert_eq!(script_calls(&second), ["Bash"], "{second:#?}");
    w.handle.stop().await;
    while w.next().await.is_some() {}
}
