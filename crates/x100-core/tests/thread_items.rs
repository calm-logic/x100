use std::collections::BTreeSet;

use x100_core::effort::Effort;
use x100_core::event::Seq;
use x100_core::id::{ActionId, AgentId, InboxItemId, RunId, TaskId};
use x100_core::money::Usage;
use x100_core::run::Lease;
use x100_core::thread::{
    ActionBrief, ActionStep, InputKind, ItemBody, NewThreadItem, Partial, Pos, ReadState, Step,
    SubEnd, ThreadItem, ThreadKey, TurnEnd, Visibility,
};
use x100_core::time::Timestamp;

fn lease(n: u128) -> Lease {
    Lease::first(RunId::from_u128(n))
}

fn items() -> Vec<ItemBody> {
    vec![
        ItemBody::Input {
            kind: InputKind::StartPack,
            text: "NAME: Lead\nYour id: agt_1\n".into(),
            inbox: vec![],
        },
        ItemBody::Input {
            kind: InputKind::Steer,
            text: "focus on tests".into(),
            inbox: vec![InboxItemId::from_u128(4)],
        },
        ItemBody::TurnStarted,
        ItemBody::Text {
            text: "hi\nthere".into(),
        },
        ItemBody::Thinking {
            text: "Looking at the schema first.".into(),
        },
        ItemBody::ToolCall {
            call: "c1".into(),
            name: "bash".into(),
            input: serde_json::json!({"command": "ls", "args": [1, 2]}),
        },
        ItemBody::ToolResult {
            call: "c1".into(),
            output: "o".into(),
            is_error: true,
        },
        ItemBody::Command {
            call: "cmd1".into(),
            command: "cargo test".into(),
            cwd: Some("/work".into()),
            output: Some("ok".into()),
            exit_code: Some(0),
            is_error: false,
        },
        ItemBody::FileChange {
            call: "fc1".into(),
            changes: serde_json::json!([{"path": "a.rs"}]),
            status: Some("completed".into()),
            is_error: false,
        },
        ItemBody::SubagentStart {
            call: "toolu_1".into(),
            child_run: Some(RunId::subagent(RunId::from_u128(1), "toolu_1")),
            kind: Some("general-purpose".into()),
            description: Some("look around".into()),
            model: Some("claude-haiku-5-5".into()),
            agent: Some("a12".into()),
        },
        ItemBody::SubagentEnd {
            call: "toolu_1".into(),
            how: SubEnd::Completed {
                summary: Some("done".into()),
            },
        },
        ItemBody::Action {
            action: ActionId::from_u128(7),
            brief: ActionBrief {
                kind: "command".into(),
                text: "git status".into(),
            },
            steps: vec![ActionStep {
                at: Timestamp::from_millis(5),
                step: Step::Held,
            }],
        },
        ItemBody::Compaction {
            detail: Some("auto".into()),
        },
        ItemBody::ConnectionStarted {
            from: Some(lease(1)),
            model: "claude-sonnet-5-5".into(),
            effort: Effort::High,
        },
        ItemBody::ModelChange {
            model: "gemini-4-pro".into(),
            effort: None,
        },
        ItemBody::Warning {
            text: "rate limit soon".into(),
        },
        ItemBody::Error {
            detail: "stream broke".into(),
        },
        ItemBody::CaptureGap {
            call: Some("toolu_2".into()),
            why: Partial::SummaryOnly,
        },
        ItemBody::Usage {
            usage: Usage {
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write_short: 4,
                cache_write_long: 5,
            },
        },
        ItemBody::TurnEnded {
            how: TurnEnd::Completed,
        },
    ]
}

#[test]
fn every_thread_item_variant_round_trips() {
    let items = items();
    let kinds: BTreeSet<_> = items.iter().map(ItemBody::kind_name).collect();
    assert_eq!(kinds.len(), 19, "a variant has no sample");
    let key = ThreadKey::run(AgentId::from_u128(1), lease(1).run);
    let run = RunId::from_u128(1);
    for (idx, body) in items.into_iter().enumerate() {
        let mut new_item = NewThreadItem::for_run(
            &key,
            lease(1),
            run,
            format!("item:{idx}"),
            Timestamp::from_millis(5),
            body,
        );
        new_item.task_id = Some(TaskId::from_u128(8));
        new_item.turn = Some(3);
        new_item.visibility = Visibility::RunPrivate;
        new_item.read_state = Some(ReadState::Unread);
        let stored = new_item.into_stored(Pos(idx as u64 + 1), Seq(7));
        let json = serde_json::to_string(&stored).unwrap();
        let back: ThreadItem = serde_json::from_str(&json).unwrap();
        assert_eq!(back, stored, "{json}");
    }
}

#[test]
fn subagent_run_id_is_deterministic_and_distinct() {
    let parent = RunId::from_u128(42);
    let a1 = RunId::subagent(parent, "toolu_1");
    let a2 = RunId::subagent(parent, "toolu_1");
    let b = RunId::subagent(parent, "toolu_2");
    assert_eq!(a1, a2);
    assert_ne!(a1, b);
    assert_ne!(a1, parent);
    assert!(a1.to_string().starts_with("run_"));
}
