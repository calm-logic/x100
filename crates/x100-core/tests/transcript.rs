//! Every kind of transcript item survives the trip to JSON and back.

use std::collections::BTreeSet;

use x100_core::id::{DriverId, InboxItemId, TaskId};
use x100_core::money::Usage;
use x100_core::time::Timestamp;
use x100_core::transcript::{Entry, Item, Partial, SubEnd, SubEvent, TurnEnd};

fn driver(n: u128) -> DriverId {
    DriverId::from_u128(n)
}

fn items() -> Vec<Item> {
    vec![
        Item::StartPack {
            text: "ROLE: Chief\nYour id: agt_1\n".into(),
        },
        Item::TurnStarted,
        Item::Text {
            text: "hi\nthere".into(),
        },
        Item::ToolCall {
            call: "c1".into(),
            name: "bash".into(),
            input: serde_json::json!({"command": "ls", "args": [1, 2]}),
        },
        Item::ToolOutput {
            call: "c1".into(),
            chunk: "\u{1b}[32mok\u{1b}[0m\r\n".into(),
        },
        Item::ToolResult {
            call: "c1".into(),
            output: "o".into(),
            is_error: true,
        },
        Item::Usage {
            usage: Usage {
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write_short: 4,
                cache_write_long: 5,
            },
        },
        Item::TurnEnded {
            how: TurnEnd::Completed,
        },
        Item::TurnEnded {
            how: TurnEnd::Failed { detail: "x".into() },
        },
        Item::TurnEnded {
            how: TurnEnd::Interrupted,
        },
        Item::DriverChanged { from: None },
        Item::DriverChanged {
            from: Some(driver(1)),
        },
        Item::Input {
            text: "Inbox:\n- a message".into(),
            inbox: vec![InboxItemId::from_u128(4)],
        },
        Item::Thinking {
            text: "Looking at the schema first.".into(),
        },
        Item::Subagent {
            call: "toolu_1".into(),
            event: SubEvent::Started {
                kind: Some("general-purpose".into()),
                description: Some("look around".into()),
                model: Some("claude-haiku-5-5".into()),
                agent: Some("a12".into()),
            },
        },
        Item::Subagent {
            call: "toolu_1".into(),
            event: SubEvent::Ended {
                how: SubEnd::Completed {
                    summary: Some("done".into()),
                },
            },
        },
        Item::Subagent {
            call: "toolu_1".into(),
            event: SubEvent::Ended {
                how: SubEnd::Failed {
                    detail: "no".into(),
                },
            },
        },
        Item::Subagent {
            call: "agent:a12".into(),
            event: SubEvent::Partial {
                why: Partial::Unattributed,
            },
        },
        Item::Subagent {
            call: "toolu_1".into(),
            event: SubEvent::Partial {
                why: Partial::Gap {
                    detail: "its file never appeared".into(),
                },
            },
        },
        Item::Subagent {
            call: "toolu_2".into(),
            event: SubEvent::Partial {
                why: Partial::SummaryOnly,
            },
        },
    ]
}

/// Names each variant, exhaustively, so adding a variant without a sample above fails to compile
/// here.
fn variant(item: &Item) -> &'static str {
    match item {
        Item::StartPack { .. } => "StartPack",
        Item::TurnStarted => "TurnStarted",
        Item::Text { .. } => "Text",
        Item::ToolCall { .. } => "ToolCall",
        Item::ToolOutput { .. } => "ToolOutput",
        Item::ToolResult { .. } => "ToolResult",
        Item::Usage { .. } => "Usage",
        Item::TurnEnded { .. } => "TurnEnded",
        Item::DriverChanged { .. } => "DriverChanged",
        Item::Input { .. } => "Input",
        Item::Thinking { .. } => "Thinking",
        Item::Subagent { .. } => "Subagent",
    }
}

#[test]
fn every_transcript_item_round_trips() {
    let items = items();
    let names: BTreeSet<_> = items.iter().map(variant).collect();
    assert_eq!(names.len(), 12, "a variant has no sample");
    for item in items {
        let mut entry = Entry::new(Timestamp::from_millis(5), driver(1), item);
        entry.task = Some(TaskId::from_u128(8));
        entry.turn = Some(3);
        entry.parent = Some("toolu_1".into());
        entry.source = Some("claude:s:row:0".into());
        let json = serde_json::to_string(&entry).unwrap();
        let back: Entry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry, "{json}");
    }
}

#[test]
fn a_tool_output_is_written_as_its_call_and_chunk() {
    let item = Item::ToolOutput {
        call: "c1".into(),
        chunk: "x".into(),
    };
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        serde_json::json!({"type": "tool_output", "call": "c1", "chunk": "x"})
    );
}

#[test]
fn a_start_pack_is_written_as_its_text() {
    let item = Item::StartPack { text: "x".into() };
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        serde_json::json!({"type": "start_pack", "text": "x"})
    );
}

/// An entry written before threads were kept has none of the fields they add, and reads as an
/// entry of the driver's own thread with no task, turn or source. Its text is what
/// `crates/x100-store/tests/stored_logs` held before the change, so this fails if a field loses
/// its default.
#[test]
fn an_entry_from_before_threads_still_reads() {
    let old =
        r#"{"at":5,"driver":"drv_00000000000000000000000001","item":{"type":"text","text":"hi"}}"#;
    let entry: Entry = serde_json::from_str(old).unwrap();
    assert_eq!(
        entry,
        Entry::new(
            Timestamp::from_millis(5),
            driver(1),
            Item::Text { text: "hi".into() }
        )
    );
    assert_eq!(
        serde_json::to_string(&entry).unwrap(),
        old,
        "an entry with none of the new fields is written as it was"
    );
}
