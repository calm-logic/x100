use std::collections::BTreeMap;

use x100_core::id::AgentId;
use x100_core::thread::{
    ItemBody, Pos, ThreadItem, bound_output, display_read_call, is_display_read_call,
};
use x100_core::tool_usage::{Analyser, CallRow, report, tokens};

const CLAUDE: &str = include_str!("data/tool_usage/claude.jsonl");
const CODEX: &str = include_str!("data/tool_usage/codex.jsonl");

fn agent() -> AgentId {
    AgentId::from_u128(1)
}

fn read(recorded: &str) -> BTreeMap<String, Vec<ThreadItem>> {
    let mut threads: BTreeMap<String, Vec<ThreadItem>> = BTreeMap::new();
    for line in recorded.lines() {
        let item: ThreadItem = serde_json::from_str(line).expect("a recorded thread item");
        threads.entry(item.thread.clone()).or_default().push(item);
    }
    threads
}

fn analyse(items: &[ThreadItem]) -> Vec<CallRow> {
    let mut analyser = Analyser::new(agent());
    items.iter().for_each(|i| analyser.push(i));
    analyser.finish()
}

fn all(recorded: &str) -> Vec<CallRow> {
    read(recorded).values().flat_map(|t| analyse(t)).collect()
}

fn find<'a>(rows: &'a [CallRow], position: u64, thread_ends: &str) -> &'a CallRow {
    rows.iter()
        .find(|r| r.position == Pos(position) && r.thread.ends_with(thread_ends))
        .unwrap_or_else(|| panic!("no call at {position}"))
}

fn numbers(row: &CallRow) -> (u64, u64, u32, u64) {
    (
        row.input_tokens,
        row.result_tokens,
        row.carried_requests,
        row.carried_tokens,
    )
}

#[test]
fn a_claude_conversation_is_costed_call_by_call() {
    let threads = read(CLAUDE);
    let parent = threads
        .iter()
        .find(|(k, _)| !k.contains("toolu_sub"))
        .unwrap()
        .1;
    let rows = analyse(parent);
    assert_eq!(rows.len(), 7);

    let build = find(&rows, 5, "");
    assert_eq!(build.tool, "Bash");
    assert_eq!(build.program.as_deref(), Some("cargo"));
    assert!(build.trimmed);
    assert_eq!(build.shown, "cd crates && cargo build 2>&1 | tail -40");
    assert_eq!(numbers(build), (14, 100, 2, 200));

    let read_file = find(&rows, 6, "");
    assert_eq!(read_file.tool, "Read");
    assert_eq!(read_file.program, None);
    assert_eq!(read_file.shown, "/work/src/lib.rs");
    assert_eq!(numbers(read_file), (8, 1000, 2, 2000));

    let log = find(&rows, 10, "");
    assert_eq!(log.program.as_deref(), Some("git"));
    assert!(log.trimmed);
    assert_eq!(numbers(log), (11, 9, 1, 9));

    let grep = find(&rows, 13, "");
    assert!(!grep.answered);
    assert_eq!(numbers(grep), (9, 0, 0, 0));
}

#[test]
fn a_compaction_ends_carrying_and_what_follows_is_counted_afresh() {
    let threads = read(CLAUDE);
    let parent = threads
        .iter()
        .find(|(k, _)| !k.contains("toolu_sub"))
        .unwrap()
        .1;
    let rows = analyse(parent);

    let search = find(&rows, 15, "");
    assert_eq!(search.program.as_deref(), Some("rg"));
    assert!(!search.trimmed);
    assert_eq!(numbers(search), (9, 200, 2, 400));

    let subagent = find(&rows, 17, "");
    assert_eq!(subagent.tool, "subagent");
    assert_eq!(subagent.shown, "look around");
    assert_eq!(numbers(subagent), (3, 10, 1, 10));

    let empty = find(&rows, 20, "");
    assert_eq!(empty.program.as_deref(), Some("nextest"));
    assert_eq!(numbers(empty), (11, 0, 0, 0));
    assert!(empty.answered);
}

#[test]
fn a_subagent_is_carried_in_its_own_context_and_not_the_parents() {
    let threads = read(CLAUDE);
    let child = threads
        .iter()
        .find(|(k, _)| k.contains("toolu_sub"))
        .unwrap()
        .1;
    let rows = analyse(child);
    assert_eq!(rows.len(), 1);
    assert_eq!(numbers(&rows[0]), (8, 1000, 1, 1000));
    assert_eq!(rows[0].program.as_deref(), Some("nextest"));

    let whole = report(all(CLAUDE), 0, 20);
    let carried: u64 = whole.by_tool.iter().map(|r| r.carried_tokens).sum();
    assert_eq!(carried, 200 + 2000 + 9 + 400 + 10 + 1000);
}

#[test]
fn the_tables_add_up_and_rank_by_carried_tokens() {
    let usage = report(all(CLAUDE), 100_000, 3);
    assert_eq!(usage.input_tokens, 100_000);
    assert_eq!(usage.total.calls, 8);
    assert_eq!(usage.total.result_tokens, 100 + 1000 + 9 + 200 + 10 + 1000);
    assert_eq!(usage.total.carried_tokens, 3619);
    let tools: Vec<_> = usage
        .by_tool
        .iter()
        .map(|r| (r.name.as_str(), r.calls, r.carried_tokens))
        .collect();
    assert_eq!(
        tools,
        [
            ("Read", 1, 2000),
            ("Bash", 5, 1609),
            ("subagent", 1, 10),
            ("Grep", 1, 0)
        ]
    );
    let programs: Vec<_> = usage
        .by_program
        .iter()
        .map(|r| (r.name.as_str(), r.calls, r.trimmed, r.carried_tokens))
        .collect();
    assert_eq!(
        programs,
        [
            ("nextest", 2, 0, 1000),
            ("rg", 1, 0, 400),
            ("cargo", 1, 1, 200),
            ("git", 1, 1, 9)
        ]
    );
    let top: Vec<_> = usage.top_calls.iter().map(|c| c.carried_tokens).collect();
    assert_eq!(top, [2000, 1000, 400]);
}

#[test]
fn a_codex_conversation_counts_commands_and_a_resumed_connection_keeps_carrying() {
    let rows = all(CODEX);
    assert_eq!(rows.len(), 5);

    let test = find(&rows, 3, "");
    assert_eq!(test.tool, "shell");
    assert_eq!(test.program.as_deref(), Some("cargo"));
    assert!(test.trimmed);
    assert_eq!(numbers(test), (13, 500, 5, 2500));

    let empty = find(&rows, 4, "");
    assert_eq!(empty.program.as_deref(), Some("rg"));
    assert!(empty.answered);
    assert_eq!(numbers(empty), (7, 0, 4, 0));

    let patch = find(&rows, 5, "");
    assert_eq!(patch.tool, "apply_patch");
    assert_eq!(numbers(patch), (8, 3, 3, 9));

    let interrupted = find(&rows, 6, "");
    assert!(!interrupted.answered);
    assert_eq!(numbers(interrupted), (7, 0, 0, 0));

    let status = find(&rows, 10, "");
    assert_eq!(status.program.as_deref(), Some("git"));
    assert_eq!(numbers(status), (7, 10, 1, 10));
}

#[test]
fn a_connection_that_did_not_resume_starts_a_new_context() {
    let mut items = read(CODEX).into_values().next().unwrap();
    let ItemBody::ConnectionStarted { from, .. } = &mut items[7].body else {
        panic!("the resumed connection");
    };
    *from = None;
    let rows = analyse(&items);
    assert_eq!(numbers(find(&rows, 3, "")), (13, 500, 3, 1500));
    assert_eq!(numbers(find(&rows, 5, "")), (8, 3, 1, 3));
}

#[test]
fn a_transcript_without_usage_counts_is_costed_all_the_same() {
    let mut items = read(CLAUDE).into_values().next().unwrap();
    items.retain(|i| !matches!(i.body, ItemBody::Usage { .. }));
    assert_eq!(
        analyse(&items),
        analyse(&read(CLAUDE).into_values().next().unwrap())
    );
    let usage = report(all(CODEX), 0, 20);
    assert_eq!(usage.input_tokens, 0);
    assert_eq!(usage.total.carried_tokens, 2500 + 9 + 10);
}

#[test]
fn the_estimate_counts_ascii_by_quarters_and_every_other_character_whole() {
    assert_eq!(tokens(""), 0);
    assert_eq!(tokens("abcd"), 1);
    assert_eq!(tokens("abcde"), 2);
    assert_eq!(tokens("日本語"), 3);
    assert_eq!(tokens("🎉"), 1);
    assert_eq!(tokens("héllo"), 2);
}

fn command_item(output: String) -> ThreadItem {
    let mut item = read(CODEX).into_values().next().unwrap().remove(2);
    let ItemBody::Command { output: o, .. } = &mut item.body else {
        panic!("a command");
    };
    *o = Some(output);
    item
}

#[test]
fn a_result_cut_to_the_stored_limit_is_costed_at_its_whole_size() {
    let whole = "a".repeat(164 * 1024);
    let rows = {
        let mut analyser = Analyser::new(agent());
        analyser.push(&command_item(bound_output(whole.clone())));
        analyser.finish()
    };
    assert_eq!(rows[0].result_tokens, tokens(&whole));
    assert_eq!(rows[0].result_tokens, 41_984);
}

#[test]
fn a_huge_result_does_not_overflow() {
    let rows = {
        let mut analyser = Analyser::new(agent());
        analyser.push(&command_item("é".repeat(60_000)));
        analyser.finish()
    };
    assert_eq!(rows[0].result_tokens, 60_000);
}

#[test]
fn a_result_for_a_call_that_was_never_seen_is_ignored() {
    let items = read(CLAUDE).into_values().next().unwrap();
    let orphan: Vec<_> = items
        .into_iter()
        .filter(|i| !matches!(&i.body, ItemBody::ToolCall { call, .. } if call == "toolu_1"))
        .collect();
    let rows = analyse(&orphan);
    assert!(rows.iter().all(|r| r.position != Pos(5)));
    assert_eq!(rows.len(), 6);
}

#[test]
fn an_empty_thread_has_no_calls_and_an_empty_report() {
    let usage = report(Vec::new(), 0, 20);
    assert_eq!(usage.total.calls, 0);
    assert!(usage.by_tool.is_empty() && usage.top_calls.is_empty());
}

fn body_at(position: u64, body: ItemBody) -> ThreadItem {
    let mut item = read(CODEX).into_values().next().unwrap().remove(0);
    item.position = Pos(position);
    item.body = body;
    item
}

fn shell(call: &str, command: &str, output: String) -> ItemBody {
    ItemBody::Command {
        call: call.into(),
        command: command.into(),
        cwd: None,
        output: Some(output),
        exit_code: Some(0),
        is_error: false,
    }
}

fn display_read(command: &str, index: usize) -> [ItemBody; 2] {
    let call = display_read_call(command, index);
    [
        ItemBody::ToolCall {
            call: call.clone(),
            name: "read_file".into(),
            input: serde_json::json!({ "path": "f.rs" }),
        },
        ItemBody::ToolResult {
            call,
            output: String::new(),
            is_error: false,
        },
    ]
}

fn run(bodies: Vec<ItemBody>) -> Vec<CallRow> {
    let items: Vec<_> = bodies
        .into_iter()
        .zip(1..)
        .map(|(body, at)| body_at(at, body))
        .collect();
    analyse(&items)
}

fn five_reads_after_a_build(marked: bool) -> Vec<ItemBody> {
    let request = |bodies: &mut Vec<ItemBody>| {
        if marked {
            bodies.push(ItemBody::ModelRequest);
        }
    };
    let mut bodies = Vec::new();
    request(&mut bodies);
    bodies.push(shell("build", "cargo test", "a".repeat(4000)));
    for n in 0..5 {
        request(&mut bodies);
        let call = format!("cat{n}");
        bodies.extend(display_read(&call, 0));
        bodies.push(shell(&call, &format!("cat f{n}.rs"), String::new()));
    }
    request(&mut bodies);
    bodies.push(ItemBody::Text {
        text: "Done.".into(),
    });
    bodies
}

#[test]
fn a_codex_read_is_one_command_and_one_request_not_three_rows() {
    for marked in [true, false] {
        let rows = run(five_reads_after_a_build(marked));
        assert_eq!(rows.len(), 6, "marked {marked}");
        assert!(rows.iter().all(|r| r.tool == "shell"), "marked {marked}");
        assert_eq!(rows[0].result_tokens, 1000);
        assert_eq!(rows[0].carried_requests, 6, "marked {marked}");
        assert_eq!(rows[0].carried_tokens, 6000, "marked {marked}");
    }
}

#[test]
fn commands_of_one_model_request_are_one_request_however_their_results_interleave() {
    let rows = run(vec![
        ItemBody::ModelRequest,
        shell("a", "echo one", "x".repeat(400)),
        shell("b", "echo two", "y".repeat(800)),
        ItemBody::ModelRequest,
        ItemBody::Text {
            text: "Done.".into(),
        },
        ItemBody::ModelRequest,
        ItemBody::Text {
            text: "More.".into(),
        },
    ]);
    assert_eq!(
        rows.iter()
            .map(|r| (r.call.as_str(), r.carried_requests, r.carried_tokens))
            .collect::<Vec<_>>(),
        [("a", 2, 200), ("b", 2, 400)]
    );
}

#[test]
fn a_connection_that_marks_no_requests_after_one_that_did_is_read_by_item_order_again() {
    let started = |from| ItemBody::ConnectionStarted {
        from,
        model: "m".into(),
        effort: x100_core::effort::Effort::Low,
    };
    let rows = run(vec![
        started(None),
        ItemBody::ModelRequest,
        shell("a", "ls", "x".repeat(40)),
        ItemBody::ModelRequest,
        ItemBody::Text {
            text: "One.".into(),
        },
        started(None),
        shell("b", "ls", "x".repeat(40)),
        ItemBody::Text {
            text: "Two.".into(),
        },
    ]);
    assert_eq!(
        rows.iter()
            .map(|r| (r.call.as_str(), r.carried_requests))
            .collect::<Vec<_>>(),
        [("a", 1), ("b", 1)]
    );
}

#[test]
fn a_display_read_id_is_told_from_a_command_id() {
    assert!(is_display_read_call(&display_read_call("call_7", 2)));
    assert!(!is_display_read_call("call_7"));
    assert!(!is_display_read_call("call:read:x"));
    assert!(!is_display_read_call(":read:1"));
}
