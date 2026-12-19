use std::sync::Arc;

use x100_core::id::{AgentId, RunId};
use x100_core::run::Lease;
use x100_core::time::{FakeClock, Timestamp};
use x100_core::tool_usage::{Analyser, CallRow};
use x100_store::ProjectStore;

use crate::claude::stream::ClaudeStream;
use crate::codex::rpc::CodexRpc;
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, Protocol};
use crate::replay_store_tests::{ingest, spec};

const CODEX_WIRE: &str = include_str!("../tests/fixtures/codex-0.177.4-tool-usage/wire.jsonl");
const CLAUDE_STREAM: &str =
    include_str!("../tests/fixtures/claude-2.1.333-stream-subagents/stream.jsonl");

fn calls_of(store: &ProjectStore, agent: AgentId) -> Vec<CallRow> {
    let mut calls = Vec::new();
    for summary in store.threads.list_threads(agent).unwrap() {
        let mut analyser = Analyser::new(agent);
        for item in store
            .threads
            .read_thread(&summary.thread, None, 1000)
            .unwrap()
        {
            analyser.push(&item);
        }
        calls.extend(analyser.finish());
    }
    calls
}

fn replay(outputs: &[ConnectionOutput], agent: AgentId, lease: Lease) -> Vec<CallRow> {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    ingest(&store, agent, lease, lease.run, outputs);
    calls_of(&store, agent)
}

fn codex_outputs() -> Vec<ConnectionOutput> {
    let mut p = CodexRpc::new(
        &spec("gpt-6-luna"),
        crate::codex::models()[3].levels[0].1,
        false,
    );
    let mut fx = Effects::default();
    for line in CODEX_WIRE.lines() {
        p.line(line, &mut fx);
    }
    fx.emit
}

fn claude_outputs() -> Vec<ConnectionOutput> {
    let mut claude = ClaudeStream::new(
        String::new(),
        String::new(),
        false,
        Some("s".into()),
        Lease::first(RunId::from_u128(1)),
    );
    let mut fx = Effects::default();
    for line in CLAUDE_STREAM.lines() {
        claude.line(line, &mut fx);
    }
    fx.emit
}

type Shape<'a> = (&'a str, Option<&'a str>, bool, u64, u64, u32, u64);

fn shape(calls: &[CallRow]) -> Vec<Shape<'_>> {
    calls
        .iter()
        .map(|c| {
            (
                c.tool.as_str(),
                c.program.as_deref(),
                c.trimmed,
                c.input_tokens,
                c.result_tokens,
                c.carried_requests,
                c.carried_tokens,
            )
        })
        .collect()
}

#[test]
fn recorded_codex_reads_count_once_parallel_commands_share_a_request_and_a_compaction_ends_carrying()
 {
    let lease = Lease::first(RunId::from_u128(10));
    let calls = replay(&codex_outputs(), AgentId::from_u128(1), lease);
    assert_eq!(
        shape(&calls),
        [
            ("shell", Some("cat"), false, 7, 5, 2, 10),
            ("shell", Some("echo"), false, 9, 2, 1, 2),
            ("shell", Some("echo"), true, 13, 5, 1, 5),
            ("shell", Some("echo"), false, 7, 2, 1, 2),
        ]
    );
    assert!(calls.iter().all(|c| c.answered));
}

#[test]
fn a_recorded_codex_read_command_leaves_no_read_file_call_behind() {
    let lease = Lease::first(RunId::from_u128(10));
    let calls = replay(&codex_outputs(), AgentId::from_u128(1), lease);
    assert!(calls.iter().all(|c| c.tool == "shell"), "{calls:#?}");
}

#[test]
fn recorded_claude_subagents_are_their_own_conversations() {
    let lease = Lease::first(RunId::from_u128(1));
    let calls = replay(&claude_outputs(), AgentId::from_u128(2), lease);
    assert_eq!(
        shape(&calls),
        [
            ("Agent", None, false, 23, 260, 4, 1040),
            ("Agent", None, false, 23, 260, 3, 780),
            ("Bash", Some("echo"), false, 13, 3, 1, 3),
        ]
    );
}
