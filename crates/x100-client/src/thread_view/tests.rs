use super::*;
use crate::fixtures::{info, run_item};
use serde_json::Value;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::thread::{ItemBody, Pos, SubEnd, ThreadItem, ThreadKind, ThreadState, Visibility};
use x100_core::time::Timestamp;

fn view(items: Vec<ItemBody>) -> View {
    let mut v = View::default();
    for (i, body) in items.into_iter().enumerate() {
        let n = i as u64;
        v.push(run_item(n + 1, 1_000 + n, format!("i-{i}"), body));
    }
    v
}

fn row(thread: &str, position: u64, after: u64, at: u64) -> ThreadItem {
    ThreadItem {
        thread: thread.into(),
        position: Pos(position),
        after: Seq(after),
        thread_kind: ThreadKind::Run,
        run_id: None,
        task_id: None,
        agent_id: None,
        lease: None,
        parent_call: None,
        turn: Some(1),
        author: "agent".into(),
        at: Timestamp::from_millis(at),
        visibility: Visibility::RunPrivate,
        item_id: format!("{thread}-{position}"),
        streaming: false,
        read_state: None,
        body: ItemBody::Text {
            text: format!("{thread} {position}"),
        },
    }
}

#[test]
fn an_agents_rows_keep_each_threads_order_when_the_clock_steps_back() {
    let a = vec![
        row("a", 1, 10, 10_000),
        row("a", 2, 14, 9_000),
        row("a", 3, 14, 8_000),
    ];
    let b = vec![row("b", 1, 12, 9_500), row("b", 2, 13, 9_400)];
    let order: Vec<_> = in_thread_order(vec![a, b])
        .into_iter()
        .map(|r| (r.thread, r.position.0))
        .collect();
    assert_eq!(
        order,
        [("a", 1), ("b", 1), ("b", 2), ("a", 2), ("a", 3)].map(|(t, p)| (t.to_string(), p))
    );
}

fn call(id: &str, name: &str, input: Value) -> ItemBody {
    ItemBody::ToolCall {
        call: id.into(),
        name: name.into(),
        input,
    }
}

fn result(id: &str) -> ItemBody {
    ItemBody::ToolResult {
        call: id.into(),
        output: "ok".into(),
        is_error: false,
    }
}

#[test]
fn work_between_messages_folds_into_one_summary_row_and_a_message_breaks_it() {
    let v = view(vec![
        ItemBody::Text {
            text: "Starting.".into(),
        },
        call(
            "a",
            "Edit",
            serde_json::json!({"file_path": "/w/a.rs", "old_string": "x"}),
        ),
        result("a"),
        call(
            "b",
            "Edit",
            serde_json::json!({"file_path": "/w/a.rs", "old_string": "y"}),
        ),
        result("b"),
        call("c", "Bash", serde_json::json!({"command": "cargo test"})),
        result("c"),
        ItemBody::Text {
            text: "Done.".into(),
        },
        call("d", "Bash", serde_json::json!({"command": "git status"})),
        call("e", "Bash", serde_json::json!({"command": "git diff"})),
    ]);
    let shown = items(&v);
    let kinds: Vec<&str> = shown
        .iter()
        .map(|s| match &s.item {
            Item::Message { .. } => "message",
            Item::Group(_) => "work",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["message", "work", "message", "work"]);
    let summaries: Vec<String> = shown
        .iter()
        .filter_map(|s| match &s.item {
            Item::Group(g) => Some(g.summary()),
            _ => None,
        })
        .collect();
    assert_eq!(
        summaries,
        ["Changed 1 file and ran 3 commands", "Ran 2 commands"]
    );
    assert!(matches!(&shown[3].item, Item::Group(g) if g.running()));
}

#[test]
fn a_command_on_another_machine_is_one_block_that_names_the_machine() {
    let id = x100_core::id::ActionId::from_u128(9);
    let remote = |exit_code| ItemBody::Command {
        call: id.to_string(),
        command: "swift test".into(),
        cwd: Some("mac:~/work".into()),
        output: Some("[stderr]\nboom\n[ended] exit code 1".into()),
        exit_code,
        is_error: true,
    };
    let around = |shown_as: Vec<ItemBody>| {
        let mut rows = vec![call(
            "a",
            "mcp__x100__remote_run",
            serde_json::json!({"environment": "mac"}),
        )];
        rows.extend(shown_as);
        rows
    };
    let action = ItemBody::Action {
        action: id,
        brief: x100_core::thread::ActionBrief {
            kind: "tool".into(),
            text: "remote_run mac".into(),
        },
        steps: vec![],
    };
    let v = view(around(vec![action, remote(Some(1)), result("a")]));
    let shown = items(&v);
    let [
        Shown {
            item: Item::Group(group),
            ..
        },
    ] = shown.as_slice()
    else {
        panic!("{shown:#?}");
    };
    let [Part::Call { tool, .. }] = group.parts.as_slice() else {
        panic!("{:#?}", group.parts);
    };
    assert_eq!(call_line(tool), "mac:~/work $ swift test");
    assert_eq!(call_input(tool), "mac:~/work $ swift test");
    let (output, failed) = tool.result.as_ref().unwrap();
    assert!(*failed && output.contains("[ended] exit code 1"));

    let refused = ItemBody::ToolResult {
        call: "a".into(),
        output: "the machine was removed".into(),
        is_error: true,
    };
    let v = view(around(vec![refused]));
    assert_eq!(items(&v).len(), 1, "a refusal is still shown");
}

#[test]
fn a_call_is_one_line_of_what_it_ran_or_touched() {
    let tool = |name: &str, input: Value| Tool {
        at: Timestamp::from_millis(0),
        turn: None,
        call: "t".into(),
        name: name.into(),
        input,
        live: String::new(),
        result: None,
    };
    assert_eq!(
        call_line(&tool(
            "Bash",
            serde_json::json!({"command": "cat >> notes.md <<'EOF'\nhello\nEOF"})
        )),
        "cat >> notes.md <<'EOF' hello EOF"
    );
    assert_eq!(
        call_line(&tool(
            "shell",
            serde_json::json!({"command": ["bash", "-lc", "cargo build"]})
        )),
        "cargo build"
    );
    assert_eq!(
        call_line(&tool("Read", serde_json::json!({"file_path": "/w/a.rs"}))),
        "Read /w/a.rs"
    );
    assert_eq!(
        call_line(&tool(
            "mcp__x100__comment",
            serde_json::json!({"on": "tsk_1", "text": "b"})
        )),
        "comment tsk_1"
    );
}

#[test]
fn a_spawning_call_is_the_subagent_card_and_a_call_with_no_child_is_a_delegated_row() {
    let v = view(vec![
        call(
            "toolu_a",
            "Agent",
            serde_json::json!({"description": "look"}),
        ),
        ItemBody::SubagentStart {
            call: "toolu_a".into(),
            child_run: None,
            kind: Some("Explore".into()),
            description: Some("look".into()),
            model: None,
            agent: None,
        },
        call(
            "toolu_b",
            "Task",
            serde_json::json!({"description": "summary only"}),
        ),
        result("toolu_b"),
    ]);
    let shown = items(&v);
    assert_eq!(shown.len(), 2, "{shown:#?}");
    assert!(matches!(&shown[0].item, Item::Subagent(s) if s.call == "toolu_a"));
    assert!(matches!(&shown[1].item, Item::Delegated(t, None) if t.call == "toolu_b"));
}

#[test]
fn an_x100_delegation_is_a_delegated_row_naming_the_run_it_started() {
    let agent = x100_core::id::AgentId::from_u128(41);
    let run = x100_core::id::RunId::from_u128(42);
    let reply = serde_json::json!({"task": "tsk_01M74XBRM0S38X4K9FAXSEZCHC", "agent": agent, "run": run, "pending": true});
    let v = view(vec![
        call(
            "call-1",
            "mcp__x100__delegate",
            serde_json::json!({"title": "Copy"}),
        ),
        ItemBody::ToolResult {
            call: "call-1".into(),
            output: reply.to_string(),
            is_error: false,
        },
        call(
            "call-2",
            "delegate",
            serde_json::json!({"title": "Refused"}),
        ),
        ItemBody::ToolResult {
            call: "call-2".into(),
            output: reply.to_string(),
            is_error: true,
        },
    ]);
    let shown = items(&v);
    assert_eq!(shown.len(), 2, "{shown:#?}");
    let want = ThreadKey::run(agent, run);
    assert!(
        matches!(&shown[0].item, Item::Delegated(t, Some(k)) if t.call == "call-1" && *k == want),
        "{shown:#?}"
    );
    assert!(matches!(&shown[1].item, Item::Group(_)), "{shown:#?}");
}

#[test]
fn a_thought_shows_its_first_line() {
    assert_eq!(
        first_line("\n  **Checking the schema**\nThen the rest."),
        "Checking the schema"
    );
}

#[test]
fn a_run_whose_connection_the_state_no_longer_holds_is_numbered_among_the_runs_listed() {
    let f = x100_core::testing::fernleaf();
    let p = ProjectState::fold(&f.log).expect("the log folds");
    let mut all = [
        info(0x9002, ThreadState::Ended, 30),
        info(0x9001, ThreadState::Ended, 10),
        info(0x9003, ThreadState::Running, 20),
    ];
    for t in &mut all {
        t.key.agent = f.research;
    }
    let number = |run: u128| {
        let key = ThreadKey::run(f.research, x100_core::id::RunId::from_u128(run));
        super::number(&p, &key, &all)
    };
    assert_eq!([number(0x9001), number(0x9003), number(0x9002)], [1, 2, 3]);
}

#[test]
fn the_runs_going_come_first_in_the_order_they_started_and_the_newest_going_is_current() {
    let all = [
        info(1, ThreadState::Ended, 10),
        info(2, ThreadState::Running, 30),
        info(3, ThreadState::Idle, 20),
        info(4, ThreadState::Failed, 40),
    ];
    let runs = runs(&all);
    let ids = |v: &[ThreadInfo]| v.iter().map(|t| t.key.run).collect::<Vec<_>>();
    assert_eq!(
        ids(&runs.active),
        [
            x100_core::id::RunId::from_u128(3),
            x100_core::id::RunId::from_u128(2)
        ]
    );
    assert_eq!(
        ids(&runs.earlier),
        [
            x100_core::id::RunId::from_u128(4),
            x100_core::id::RunId::from_u128(1)
        ]
    );
    assert_eq!(
        runs.current().map(|t| t.key.run),
        Some(x100_core::id::RunId::from_u128(2))
    );
    let none = super::runs(&[
        info(1, ThreadState::Ended, 10),
        info(4, ThreadState::Failed, 40),
    ]);
    assert_eq!(
        none.current().map(|t| t.key.run),
        Some(x100_core::id::RunId::from_u128(4))
    );
}

#[test]
fn a_subagent_works_while_its_parent_lives_and_is_unfinished_after() {
    let v = view(vec![
        ItemBody::SubagentStart {
            call: "a".into(),
            child_run: None,
            kind: None,
            description: Some("one".into()),
            model: None,
            agent: None,
        },
        ItemBody::SubagentStart {
            call: "b".into(),
            child_run: None,
            kind: None,
            description: Some("two".into()),
            model: None,
            agent: None,
        },
        ItemBody::SubagentEnd {
            call: "b".into(),
            how: SubEnd::Completed { summary: None },
        },
    ]);
    let sub = v.subagent_of("a").unwrap();
    assert_eq!(sub_state(sub, true), SubState::Working);
    assert_eq!(sub_state(sub, false), SubState::Unfinished);
    let (p, d) = (ProjectState::default(), DaemonState::default());
    let working = info(1, ThreadState::Running, 0);
    assert_eq!(
        header(&p, &d, &working, Some(&v)).status,
        "waiting on a subagent",
        "the header says what the foot did: one subagent still works"
    );
    assert_eq!(header(&p, &d, &working, None).status, "running");
    let ended = info(1, ThreadState::Ended, 0);
    assert_eq!(header(&p, &d, &ended, Some(&v)).status, "ended");
}

#[test]
fn a_subagent_with_no_recorded_end_has_ended_once_its_run_is_not_live() {
    let (p, d) = (ProjectState::default(), DaemonState::default());
    let mut child = info(1, ThreadState::Running, 0);
    child.key = child.key.child("toolu_a");
    let shown = header(&p, &d, &child, None);
    assert_eq!(shown.status, "ended");
    assert!(shown.facts.contains(&("State", "Ended".to_owned())));
}

#[test]
fn two_accounts_without_labels_are_told_apart_by_their_login_folder() {
    let mut d = DaemonState::fold(&x100_core::testing::daemon_log(Timestamp::from_millis(0)))
        .expect("the log folds");
    let first = d
        .harness(x100_core::testing::CLAUDE)
        .expect("the harness")
        .clone();
    let account = |n: u128, folder: &str| x100_core::harness::Harness {
        id: x100_core::id::HarnessId::from_u128(n),
        login: Some(x100_core::harness::Login(folder.into())),
        ..first.clone()
    };
    let after = d.seq().map_or(0, |s| s.0);
    for (n, folder) in [(1, "/logins/home"), (2, "/logins/work")] {
        d.apply(&x100_core::event::Envelope {
            seq: Seq(after + n),
            at: Timestamp::from_millis(0),
            by: x100_core::party::Actor::Daemon,
            event: x100_core::event::DaemonEvent::HarnessAdded(account(90 + u128::from(n), folder)),
        })
        .expect("the account is added");
    }
    let shown = [91, 92].map(|n| {
        let mut run = info(1, ThreadState::Running, 0);
        run.harness = Some(x100_core::id::HarnessId::from_u128(n));
        header(&ProjectState::default(), &d, &run, None).facts[0].clone()
    });
    assert_eq!(
        shown,
        ["Claude Code \u{b7} home", "Claude Code \u{b7} work"].map(|a| ("Account", a.to_owned()))
    );
}

#[test]
fn a_partial_capture_is_said_in_the_header_and_a_whole_one_says_nothing() {
    let (p, d) = (ProjectState::default(), DaemonState::default());
    let mut whole = info(1, ThreadState::Ended, 0);
    assert_eq!(header(&p, &d, &whole, None).partial, None);
    whole.capture = x100_core::thread::Capture::Partial {
        why: vec![x100_core::thread::Partial::SummaryOnly],
    };
    assert_eq!(
        header(&p, &d, &whole, None).partial.as_deref(),
        Some("This capture is partial: only its summary was captured.")
    );
    assert!(
        !header(&p, &d, &whole, None).line().contains("partial"),
        "the header's one line stays short"
    );
}

#[test]
fn a_subagent_rows_call_is_read_back_from_its_key() {
    let v = view(vec![ItemBody::SubagentStart {
        call: "toolu_a".into(),
        child_run: None,
        kind: None,
        description: None,
        model: None,
        agent: None,
    }]);
    let key = items(&v)
        .into_iter()
        .find(|s| matches!(s.item, Item::Subagent(_)))
        .expect("a subagent row")
        .key;
    assert_eq!(subagent_call(&key), Some("toolu_a"));
    assert_eq!(
        subagent_call(&format!("agt_1/run_1:{key}")),
        Some("toolu_a")
    );
    assert_eq!(subagent_call("boundary"), None);
}

#[test]
fn warnings_errors_and_failed_turns_lose_their_terminal_colour_codes() {
    let coloured = "last stderr: \u{1b}[2m2026-12-11\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m no route";
    let v = view(vec![
        ItemBody::Warning {
            text: coloured.into(),
        },
        ItemBody::Error {
            detail: coloured.into(),
        },
        ItemBody::TurnEnded {
            how: TurnEnd::Failed {
                detail: coloured.into(),
            },
        },
    ]);
    let said: Vec<String> = items(&v)
        .into_iter()
        .filter_map(|r| match r.item {
            Item::Separator(at, s) => Some(s.words(at.turn)),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            "Warning: last stderr: 2026-12-11 ERROR no route",
            "Error: last stderr: 2026-12-11 ERROR no route",
            "Turn 1 failed: last stderr: 2026-12-11 ERROR no route",
        ]
    );
    assert!(
        said.iter()
            .all(|s| !s.contains('\u{1b}') && !s.contains("[0m"))
    );
}

fn pending_tool(name: &str, finished: bool) -> Tool {
    Tool {
        at: Timestamp::from_millis(0),
        turn: None,
        call: "t".into(),
        name: name.into(),
        input: Value::Null,
        live: String::new(),
        result: finished.then(|| ("ok".into(), false)),
    }
}

#[test]
fn a_wait_in_flight_is_parked_and_never_counts_as_running_work() {
    for name in ["wait", "mcp__x100__wait", "mcp_x100_wait"] {
        assert!(is_parked(&pending_tool(name, false)), "{name}");
        assert!(!is_parked(&pending_tool(name, true)), "{name} came back");
    }
    assert!(!is_parked(&pending_tool("Bash", false)));
    let group = |tools: Vec<Tool>| Group {
        parts: tools
            .into_iter()
            .map(|tool| Part::Call {
                tool,
                outcome: None,
            })
            .collect(),
        from: x100_proto::FileFrom::Main,
    };
    assert!(!group(vec![pending_tool("mcp__x100__wait", false)]).running());
    assert!(group(vec![pending_tool("Bash", false)]).running());
    assert!(
        group(vec![
            pending_tool("mcp__x100__wait", false),
            pending_tool("Bash", false)
        ])
        .running()
    );
    assert_ne!(parked_words(true), parked_words(false));
}
