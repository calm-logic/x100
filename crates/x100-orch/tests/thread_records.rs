//! What the orchestrator records of a driver for its thread: the task and the turn each entry
//! belongs to, what the driver was given, the thinking it showed, and what its subagents did,
//! under the call that spawned them. A subagent that goes on after the turn that started it is
//! the turn's, and ends nothing, bills nothing and says none of its last words. What the harness
//! gives an id for is recorded once however often it is told, and every string that is stored is
//! cleared of the credential values the daemon holds.
//!
//! On the fake harness, whose script says what each turn does.

mod common;

use common::*;
use x100_core::id::CredentialRef;
use x100_core::transcript::{Entry, Item, Pos, SubEnd, SubEvent, TurnEnd};
use x100_vault::{Redactor, SecretValue};

const SECRET: &str = "tok_live_SENTINEL_0123456789abcdef";

const SCRIPT: &str = r##"
[harness]
name = "fake-records"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: records" }
steps = [
  { run = "true" },
  { thinking = "Weighing a helper. The key is tok_live_SENTINEL_0123456789abcdef, which I must not repeat.", source = "row-1" },
  { text = "Starting the helper.", source = "row-2" },
  { text = "Starting the helper.", source = "row-2" },
  { text = "Same words", source = "row-3" },
  { text = "Same words", source = "row-4" },
  { child = "run-1", start = "Explore", detail = "look around" },
  { child = "run-1", say = "I found tok_live_SENTINEL_0123456789abcdef in the log.", source = "child-1" },
  { child = "run-1", think = "Checking the second place.", source = "child-2" },
  { child = "run-1", say = "I found tok_live_SENTINEL_0123456789abcdef in the log.", source = "child-1" },
  { usage = { input = 100, output = 10, cache_read = 0, cache_write_short = 0, cache_write_long = 0 } },
  { text = "That is all for this turn." },
]
after_end = [
  { child = "run-1", say = "Late words, after the turn.", source = "child-3" },
  { child = "run-1", end = "Done late." },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Just chatting" }
steps = [{ text = "Hello." }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

fn world_with_secret() -> (Setup<'static>, CredentialRef) {
    let reference = CredentialRef::from_u128(7);
    let secret = SecretValue::from(SECRET);
    let mut setup = Setup::new(SCRIPT);
    setup.redactor = Redactor::for_values(&[(reference, &secret)]);
    (setup, reference)
}

fn entries(w: &World) -> Vec<(Pos, Entry)> {
    w.store.transcripts.read(w.ceo, None, 10_000).unwrap()
}

fn kind_of(e: &Entry) -> &'static str {
    match &e.item {
        Item::StartPack { .. } => "start_pack",
        Item::DriverChanged { .. } => "driver_changed",
        Item::TurnStarted => "turn_started",
        Item::Input { .. } => "input",
        Item::Text { .. } => "text",
        Item::Thinking { .. } => "thinking",
        Item::ToolCall { .. } => "tool_call",
        Item::ToolOutput { .. } => "tool_output",
        Item::ToolResult { .. } => "tool_result",
        Item::Usage { .. } => "usage",
        Item::TurnEnded { .. } => "turn_ended",
        Item::Subagent { .. } => "subagent",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_recorded_with_its_task_its_input_and_its_thinking_and_a_late_subagent_changes_nothing()
 {
    let (setup, reference) = world_with_secret();
    let w = World::new(setup).await;
    let task = w.send("Start: records").await;
    w.settle().await;
    let all = entries(&w);
    let own: Vec<&(Pos, Entry)> = all.iter().filter(|(_, e)| e.parent.is_none()).collect();
    let driver = all[0].1.driver;

    // Each entry of the turn names the driver's task and its turn; the start pack and the change
    // of driver come before any turn and name none.
    let turn_entries: Vec<_> = own
        .iter()
        .filter(|(_, e)| e.turn == Some(1))
        .map(|(_, e)| e)
        .collect();
    assert!(!turn_entries.is_empty());
    assert!(
        turn_entries
            .iter()
            .all(|e| e.task == Some(task) && e.driver == driver)
    );
    assert!(
        own.iter()
            .any(|(_, e)| matches!(e.item, Item::StartPack { .. }) && e.turn.is_none())
    );

    // What the driver was given, as it was given, follows the start of its turn.
    let at = own
        .iter()
        .position(|(_, e)| matches!(e.item, Item::TurnStarted))
        .unwrap();
    assert!(
        matches!(&own[at + 1].1.item, Item::Input { text, inbox }
            if text.contains("Start: records") && !inbox.is_empty()),
        "{:?}",
        own[at + 1].1.item
    );

    // The thinking the harness showed is kept, with the credential cleared.
    let thinking: Vec<_> = own
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Thinking { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thinking.len(), 1);
    assert!(thinking[0].contains("Weighing a helper."));
    assert!(thinking[0].contains(&reference.to_string()), "{thinking:?}");

    // An id told twice is recorded once; equal words under two ids are recorded twice.
    let said: Vec<_> = own
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        said.iter()
            .filter(|t| **t == "Starting the helper.")
            .count(),
        1,
        "{said:?}"
    );
    assert_eq!(
        said.iter().filter(|t| **t == "Same words").count(),
        2,
        "{said:?}"
    );

    // The subagent: its start and end are the driver's thread's; its own words are its own,
    // under the call that spawned it, in the turn that spawned it, said once.
    let child: Vec<_> = all
        .iter()
        .filter(|(_, e)| e.parent.as_deref() == Some("run-1"))
        .collect();
    let child_text: Vec<&str> = child
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        child_text,
        [
            &format!("I found {reference} in the log."),
            "Late words, after the turn."
        ],
        "{child:#?}"
    );
    assert!(
        child
            .iter()
            .all(|(_, e)| e.turn == Some(1) && e.task == Some(task))
    );
    let lifecycle: Vec<&SubEvent> = own
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Subagent { call, event } if call == "run-1" => Some(event),
            _ => None,
        })
        .collect();
    assert!(
        matches!(lifecycle[0], SubEvent::Started { kind: Some(k), description: Some(d), .. }
        if k == "Explore" && d == "look around")
    );
    assert!(
        matches!(lifecycle[1], SubEvent::Ended { how: SubEnd::Completed { summary: Some(s) } } if s == "Done late.")
    );

    // It came after the turn ended, and the turn still ended once, billed once.
    let ended_at = all
        .iter()
        .position(|(_, e)| {
            matches!(
                e.item,
                Item::TurnEnded {
                    how: TurnEnd::Completed
                }
            )
        })
        .unwrap();
    let late_at = all
        .iter()
        .position(|(_, e)| matches!(&e.item, Item::Text { text } if text == "Late words, after the turn."))
        .unwrap();
    assert!(late_at > ended_at, "the subagent went on after the turn");
    // (The chief goes on to turns of its own after this one, each numbered after it.)
    let of_turn = |kind: &str| {
        all.iter()
            .filter(|(_, e)| e.turn == Some(1) && e.parent.is_none() && kind_of(e) == kind)
            .count()
    };
    assert_eq!(of_turn("turn_ended"), 1);
    assert_eq!(of_turn("usage"), 1);
    let spent = w.state().driver(driver).unwrap().spent;
    assert_eq!(spent.usage.input, 100, "a subagent's words bill nothing");

    // Nowhere in the stored transcript, any entry's text, is the credential's value.
    let stored = serde_json::to_string(&all).unwrap();
    assert!(!stored.contains(SECRET), "the value reached the transcript");
    assert!(stored.contains(&reference.to_string()));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_turn_on_no_task_names_none_and_still_numbers_its_turn_and_records_its_input() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    w.say("Just chatting").await;
    w.settle().await;
    let all = entries(&w);
    let turn: Vec<_> = all
        .iter()
        .map(|(_, e)| e)
        .filter(|e| e.turn == Some(1))
        .collect();
    assert!(
        turn.iter()
            .any(|e| matches!(&e.item, Item::Input { text, .. } if text.contains("Just chatting")))
    );
    assert!(
        turn.iter()
            .any(|e| matches!(&e.item, Item::Text { text } if text == "Hello."))
    );
    assert!(turn.iter().all(|e| e.task.is_none()), "{turn:#?}");
    w.finish().await;
}
