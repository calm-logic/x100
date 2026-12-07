use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use x100_core::effort::Effort;
use x100_core::harness::ModelName;
use x100_core::id::{AgentId, DriverId, RunId};
use x100_core::thread::{ItemBody, NewThreadItem, Partial, Pos, SubEvent, ThreadKey, bound_output};
use x100_core::time::{FakeClock, Timestamp};
use x100_store::ProjectStore;

use crate::antigravity::acp::AntigravityAcp;
use crate::claude::stream::ClaudeStream;
use crate::claude::terminal::protocol::{ClaudeTerminal, Setup};
use crate::codex::rpc::CodexRpc;
use crate::harness::{
    CommandWrapper, DriverSpec, Expose, LoginPlace, Permissions, SpawnHook, StallPolicy,
};
use crate::output::DriverOutput;
use crate::protocol::{Effects, HookCall, Input, Protocol};
use crate::terminal::Size;
use crate::terminal::pty::Screen;

fn spec(model: &str) -> DriverSpec {
    DriverSpec {
        driver: DriverId::from_u128(10),
        model: ModelName(model.into()),
        effort: Effort::Medium,
        dir: "/work".into(),
        state: "/state".into(),
        wrap: CommandWrapper::identity(),
        expose: Expose::nothing(),
        tmp: None,
        start_pack: String::new(),
        initial_context: String::new(),
        tools: None,
        env: Vec::new(),
        stall: StallPolicy {
            silent: Duration::from_secs(60),
            while_tool_runs: Duration::from_secs(60),
            check_every: Duration::from_secs(60),
        },
        permissions: Permissions::AllowAll,
        on_spawn: SpawnHook::ignore(),
        login: None,
        resume: None,
        session_dir: None,
        long_cache: false,
    }
}

fn ingest(
    store: &ProjectStore,
    agent: AgentId,
    driver: DriverId,
    run: RunId,
    outputs: &[DriverOutput],
) {
    let mut seq = 0u64;
    for raw in outputs {
        seq += 1;
        let (parent, source, streaming, inner) = match raw {
            DriverOutput::Placed {
                parent,
                source,
                streaming,
                output,
            } => (parent.clone(), source.clone(), *streaming, &**output),
            other => (None, None, false, other),
        };
        let key = match parent {
            Some(call) => ThreadKey::driver(agent, driver).child(call),
            None => ThreadKey::driver(agent, driver),
        };
        let item_id = source.unwrap_or_else(|| format!("fallback:{seq}"));
        let body = match inner {
            DriverOutput::Text(text) => ItemBody::Text { text: text.clone() },
            DriverOutput::Thinking(text) => ItemBody::Thinking { text: text.clone() },
            DriverOutput::ToolCall { id, name, input } => ItemBody::ToolCall {
                call: id.clone(),
                name: name.clone(),
                input: input.clone(),
            },
            DriverOutput::ToolResult {
                id,
                output,
                is_error,
            } => ItemBody::ToolResult {
                call: id.clone(),
                output: bound_output(output.clone()),
                is_error: *is_error,
            },
            DriverOutput::Command {
                id,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            } => ItemBody::Command {
                call: id.clone(),
                command: command.clone(),
                cwd: cwd.clone(),
                output: output.clone().map(bound_output),
                exit_code: *exit_code,
                is_error: *is_error,
            },
            DriverOutput::FileChange {
                id,
                changes,
                status,
                is_error,
            } => ItemBody::FileChange {
                call: id.clone(),
                changes: changes.clone(),
                status: status.clone(),
                is_error: *is_error,
            },
            DriverOutput::Subagent { call, event } => match event {
                SubEvent::Started {
                    kind,
                    description,
                    model,
                    agent,
                } => ItemBody::SubagentStart {
                    call: call.clone(),
                    child_run: Some(RunId::subagent(run, call)),
                    kind: kind.clone(),
                    description: description.clone(),
                    model: model.clone(),
                    agent: agent.clone(),
                },
                SubEvent::Ended { how } => ItemBody::SubagentEnd {
                    call: call.clone(),
                    how: how.clone(),
                },
                SubEvent::Partial { why } => ItemBody::CaptureGap {
                    call: Some(call.clone()),
                    why: why.clone(),
                },
            },
            DriverOutput::CompactionBoundary(detail) => ItemBody::Compaction {
                detail: Some(detail.clone()),
            },
            DriverOutput::ModelChanged { model, effort } => ItemBody::ModelChange {
                from: None,
                model: Some(model.clone()),
                effort: effort.as_deref().and_then(|e| match e {
                    "low" => Some(Effort::Low),
                    "medium" => Some(Effort::Medium),
                    "high" => Some(Effort::High),
                    "max" | "xhigh" => Some(Effort::Max),
                    _ => None,
                }),
            },
            DriverOutput::Warning(text) => ItemBody::Warning { text: text.clone() },
            DriverOutput::CaptureGap(detail) => ItemBody::CaptureGap {
                call: None,
                why: Partial::Gap {
                    detail: detail.clone(),
                },
            },
            DriverOutput::Spent(spent) => ItemBody::Usage { usage: spent.usage },
            _ => continue,
        };
        let mut item =
            NewThreadItem::for_run(&key, run, item_id, Timestamp::from_millis(seq * 10), body);
        item.turn = Some(1);
        item.streaming = streaming;
        store.threads.upsert(item).unwrap();
    }
}

#[test]
fn claude_stream_replay_upserts_deltas_in_place_and_deduplicates_on_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(1);
    let driver = DriverId::from_u128(2);
    let run = RunId::from_driver(driver);

    let lines = [
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "message_start", "message": { "id": "msg_1" } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "Step one. " } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "Step two." } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_stop", "index": 0 } }),
        json!({ "type": "assistant", "uuid": "u-th", "session_id": "s1", "parent_tool_use_id": null,
            "message": { "id": "msg_1", "content": [{ "type": "thinking", "thinking": "Step one. Step two." }] } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "Hello " } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "world." } } }),
        json!({ "type": "stream_event", "session_id": "s1", "parent_tool_use_id": null,
            "event": { "type": "content_block_stop", "index": 1 } }),
        json!({ "type": "assistant", "uuid": "u-tx", "session_id": "s1", "parent_tool_use_id": null,
            "message": { "id": "msg_1", "content": [{ "type": "text", "text": "Hello world." }] } }),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "u-cb", "session_id": "s1",
            "compact_metadata": { "trigger": "auto", "pre_tokens": 80000 } }),
        json!({ "type": "rate_limit_event", "uuid": "u-rl", "session_id": "s1",
            "rate_limit_info": { "status": "allowed_warning", "rateLimitType": "five_hour" } }),
    ];

    for _pass in 0..2 {
        let mut p = ClaudeStream::new(
            String::new(),
            String::new(),
            false,
            Some("s1".into()),
            DriverId::from_u128(1),
        );
        let mut fx = Effects::default();
        for l in &lines {
            p.line(&l.to_string(), &mut fx);
        }
        ingest(&store, agent, driver, run, &fx.emit);
    }

    let thread = ThreadKey::driver(agent, driver).to_string();
    let rows = store.threads.read_thread(&thread, None, 100).unwrap();
    assert_eq!(rows.len(), 4, "{rows:#?}");
    assert_eq!(rows[0].position, Pos(1));
    assert!(!rows[0].streaming);
    assert_eq!(
        rows[0].body,
        ItemBody::Thinking {
            text: "Step one. Step two.".into()
        }
    );
    assert_eq!(rows[1].position, Pos(2));
    assert!(!rows[1].streaming);
    assert_eq!(
        rows[1].body,
        ItemBody::Text {
            text: "Hello world.".into()
        }
    );
    assert!(matches!(rows[2].body, ItemBody::Compaction { .. }));
    assert!(matches!(rows[3].body, ItemBody::Warning { .. }));
}

#[test]
fn claude_terminal_replay_captures_thinking_hooks_compaction_and_capture_gap_without_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let login_dir = tempfile::tempdir().unwrap();
    let session_file = login_dir.path().join("s-term.jsonl");
    std::fs::write(
        &session_file,
        concat!(
            r#"{"type":"assistant","uuid":"u1","message":{"id":"m1","content":[{"type":"thinking","thinking":"Checking files","signature":"DROP"},{"type":"redacted_thinking","data":"SEALED"},{"type":"text","text":"All set."}]}}"#,
            "\n"
        ),
    )
    .unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(3);
    let driver = DriverId::from_u128(4);
    let run = RunId::from_driver(driver);

    for _pass in 0..2 {
        let setup = Setup {
            driver: DriverId::from_u128(10),
            version: "2.1.337".into(),
            warnings: Vec::new(),
            session: "s-term".into(),
            initial_context: String::new(),
            price: crate::claude::models()[3].levels[0].1,
            window: 1_000_000,
            status: login_dir.path().join("status.json"),
            login: (
                LoginPlace::same(login_dir.path()),
                login_dir.path().join("link"),
            ),
        };
        let mut p = ClaudeTerminal::new(setup, Screen::showing(Size::default(), "IGNORED SCREEN"));
        let mut fx = Effects::default();
        p.input(Input::Turn("go".into()), &mut fx).unwrap();
        p.hook(
            HookCall {
                event: "PreToolUse".into(),
                body: json!({
                    "transcript_path": session_file.display().to_string(),
                    "tool_use_id": "call_1",
                    "tool_name": "Read",
                    "tool_input": { "path": "a.rs" }
                }),
                reply: None,
            },
            &mut fx,
        );
        p.hook(
            HookCall {
                event: "PostToolUse".into(),
                body: json!({
                    "tool_use_id": "call_1",
                    "tool_name": "Read",
                    "tool_response": "contents"
                }),
                reply: None,
            },
            &mut fx,
        );
        p.hook(
            HookCall {
                event: "PostCompact".into(),
                body: json!({ "trigger": "auto" }),
                reply: None,
            },
            &mut fx,
        );
        p.hook(
            HookCall {
                event: "StopFailure".into(),
                body: json!({ "error": "rate_limit", "last_assistant_message": "failed" }),
                reply: None,
            },
            &mut fx,
        );
        ingest(&store, agent, driver, run, &fx.emit);
    }

    let thread = ThreadKey::driver(agent, driver).to_string();
    let rows = store.threads.read_thread(&thread, None, 100).unwrap();
    let serialized = format!("{rows:?}");
    assert!(!serialized.contains("SEALED"));
    assert!(!serialized.contains("IGNORED SCREEN"));
    assert!(rows.iter().any(|r| r.body
        == ItemBody::Thinking {
            text: "Checking files".into()
        }));
    assert!(rows.iter().any(|r| r.body
        == ItemBody::Text {
            text: "All set.".into()
        }));
    assert!(
        rows.iter()
            .any(|r| matches!(r.body, ItemBody::ToolCall { ref call, .. } if call == "call_1"))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r.body, ItemBody::ToolResult { ref call, .. } if call == "call_1"))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r.body, ItemBody::Compaction { .. }))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r.body, ItemBody::CaptureGap { .. }))
    );
    assert_eq!(rows.len(), 7, "second replay must not duplicate: {rows:#?}");
}

#[test]
fn codex_replay_upserts_reasoning_text_command_file_change_and_deduplicates() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(5);
    let driver = DriverId::from_u128(6);
    let run = RunId::from_driver(driver);

    let messages = [
        json!({ "method": "item/reasoning/summaryTextDelta", "params": { "itemId": "r1", "delta": "Inspect " } }),
        json!({ "method": "item/reasoning/textDelta", "params": { "itemId": "r1", "delta": "schema." } }),
        json!({ "method": "item/completed", "params": { "item": {
            "type": "reasoning", "id": "r1",
            "summary": ["Inspect schema."],
            "content": ["Plain extra thought."],
            "encrypted_content": "TOP-SECRET-CIPHERTEXT"
        }}}),
        json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "Done " } }),
        json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "now." } }),
        json!({ "method": "item/completed", "params": { "item": { "type": "agentMessage", "id": "m1", "text": "Done now." } } }),
        json!({ "method": "item/started", "params": { "item": { "type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/work" } } }),
        json!({ "method": "item/commandExecution/outputDelta", "params": { "itemId": "c1", "delta": "a.rs\n" } }),
        json!({ "method": "item/completed", "params": { "item": { "type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/work", "status": "completed", "exitCode": 0, "aggregatedOutput": "a.rs\n" } } }),
        json!({ "method": "item/started", "params": { "item": { "type": "fileChange", "id": "f1", "changes": [{"path":"a.rs"}] } } }),
        json!({ "method": "item/completed", "params": { "item": { "type": "fileChange", "id": "f1", "status": "completed" } } }),
        json!({ "method": "thread/compacted", "params": { "turnId": "turn-1" } }),
        json!({ "method": "warning", "params": { "message": "low disk" } }),
    ];

    for _pass in 0..2 {
        let mut p = CodexRpc::new(
            &spec("gpt-6-luna"),
            crate::codex::models()[3].levels[0].1,
            false,
        );
        let mut fx = Effects::default();
        p.line(
            &json!({ "id": 1, "result": { "userAgent": "codex/0.171.0" } }).to_string(),
            &mut fx,
        );
        p.line(
            &json!({ "id": 2, "result": { "thread": { "id": "th-7" } } }).to_string(),
            &mut fx,
        );
        fx.emit.clear();
        for m in &messages {
            p.line(&m.to_string(), &mut fx);
        }
        ingest(&store, agent, driver, run, &fx.emit);
    }

    let thread = ThreadKey::driver(agent, driver).to_string();
    let rows = store.threads.read_thread(&thread, None, 100).unwrap();
    assert_eq!(rows.len(), 6, "{rows:#?}");
    assert!(!format!("{rows:?}").contains("TOP-SECRET-CIPHERTEXT"));
    assert_eq!(rows[0].position, Pos(1));
    assert!(!rows[0].streaming);
    assert_eq!(
        rows[0].body,
        ItemBody::Thinking {
            text: "Inspect schema.\n\nPlain extra thought.".into()
        }
    );
    assert_eq!(rows[1].position, Pos(2));
    assert!(!rows[1].streaming);
    assert_eq!(
        rows[1].body,
        ItemBody::Text {
            text: "Done now.".into()
        }
    );
    assert!(matches!(
        rows[2].body,
        ItemBody::Command {
            exit_code: Some(0),
            is_error: false,
            ..
        }
    ));
    assert!(!rows[2].streaming);
    assert!(matches!(
        rows[3].body,
        ItemBody::FileChange {
            is_error: false,
            ..
        }
    ));
    assert!(!rows[3].streaming);
    assert!(matches!(rows[4].body, ItemBody::Compaction { .. }));
    assert!(matches!(rows[5].body, ItemBody::Warning { .. }));
}

#[test]
fn antigravity_acp_replay_upserts_chunks_without_per_chunk_rows_and_deduplicates() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(7);
    let driver = DriverId::from_u128(8);
    let run = RunId::from_driver(driver);

    let updates = [
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Think 1. " }
        }}}),
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Think 2." }
        }}}),
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Part A, " }
        }}}),
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Part B." }
        }}}),
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "compaction", "summary": "trimmed"
        }}}),
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": {
            "sessionUpdate": "warning", "message": "quota near"
        }}}),
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "stopReason": "end_turn", "usage": { "inputTokens": 10, "outputTokens": 5 } } }),
    ];

    for _pass in 0..2 {
        let mut p = AntigravityAcp::new(
            &spec("gemini-3.8-flash"),
            crate::antigravity::models()[2].levels[0].1,
            false,
        );
        let mut fx = Effects::default();
        p.input(Input::Turn("go".into()), &mut fx).unwrap();
        for u in &updates {
            p.line(&u.to_string(), &mut fx);
        }
        ingest(&store, agent, driver, run, &fx.emit);
    }

    let thread = ThreadKey::driver(agent, driver).to_string();
    let rows = store.threads.read_thread(&thread, None, 100).unwrap();
    assert_eq!(
        rows.len(),
        5,
        "zero per-chunk rows and zero duplicates: {rows:#?}"
    );
    assert_eq!(rows[0].position, Pos(1));
    assert!(!rows[0].streaming);
    assert_eq!(
        rows[0].body,
        ItemBody::Thinking {
            text: "Think 1. Think 2.".into()
        }
    );
    assert_eq!(rows[1].position, Pos(2));
    assert!(!rows[1].streaming);
    assert_eq!(
        rows[1].body,
        ItemBody::Text {
            text: "Part A, Part B.".into()
        }
    );
    assert!(matches!(rows[2].body, ItemBody::Compaction { .. }));
    assert!(matches!(rows[3].body, ItemBody::Warning { .. }));
    assert!(matches!(rows[4].body, ItemBody::Usage { .. }));
}
