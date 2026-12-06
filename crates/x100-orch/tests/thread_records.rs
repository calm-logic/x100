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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: records" }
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: charges" }
steps = [
  { usage = { input = 100, output = 10, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-1" },
  { text = "Between." },
  { usage = { input = 100, output = 10, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-1" },
  { usage = { input = 7, output = 1, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-2" },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: replays" }
steps = [
  { run = "echo once", source = "row-9" },
  { run = "echo once", source = "row-9" },
  { run = "echo twice" },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Start: lifecycle" }
steps = [
  { run = "true" },
  { child = "run-1", start = "Explore", detail = "look around" },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Then end it" }
steps = [
  { child = "run-1", end = "Done in the next turn." },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Just chatting" }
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
    let of_turn = |kind: &str| {
        all.iter()
            .filter(|(_, e)| e.turn == Some(1) && e.parent.is_none() && kind_of(e) == kind)
            .count()
    };
    assert_eq!(of_turn("turn_ended"), 1);
    assert_eq!(of_turn("usage"), 1);
    let spent = w.state().driver(driver).unwrap().spent;
    assert_eq!(spent.usage.input, 100, "a subagent's words bill nothing");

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

#[tokio::test(flavor = "multi_thread")]
async fn a_request_told_twice_is_charged_once_and_recorded_once_and_heard_once() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    let mut heard = w.store.transcripts.follow(w.ceo, None).unwrap();
    w.send("Start: charges").await;
    w.settle().await;
    let all = entries(&w);
    let driver = all[0].1.driver;
    let usages: Vec<_> = all
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Usage { usage } => Some(usage.input),
            _ => None,
        })
        .collect();
    assert_eq!(usages, [100, 7], "recorded once each");
    assert_eq!(
        w.state().driver(driver).unwrap().spent.usage.input,
        107,
        "charged once each"
    );
    let mut told = Vec::new();
    while let Ok((_, e)) = heard.try_recv() {
        if let Item::Usage { usage } = e.item {
            told.push(usage.input);
        }
    }
    assert_eq!(told, [100, 7], "a follower hears each once");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_and_its_result_told_twice_are_recorded_once_and_heard_once() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    let mut heard = w.store.transcripts.follow(w.ceo, None).unwrap();
    w.send("Start: replays").await;
    w.settle().await;
    let all = entries(&w);
    let of = |what: fn(&Item) -> bool| all.iter().filter(|(_, e)| what(&e.item)).count();
    assert_eq!(
        of(|i| matches!(i, Item::ToolCall { input, .. } if input["command"] == "echo once")),
        1
    );
    assert_eq!(
        of(|i| matches!(i, Item::ToolResult { output, .. } if output.contains("once"))),
        1
    );
    assert_eq!(
        of(|i| matches!(i, Item::ToolCall { input, .. } if input["command"] == "echo twice")),
        1
    );
    let mut calls = 0;
    while let Ok((_, e)) = heard.try_recv() {
        if matches!(&e.item, Item::ToolCall { input, .. } if input["command"] == "echo once") {
            calls += 1;
        }
    }
    assert_eq!(calls, 1, "a follower hears the call once");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_ends_in_a_later_turn_has_its_end_in_the_turn_that_spawned_it() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    w.send("Start: lifecycle").await;
    w.settle().await;
    w.say("Then end it").await;
    w.settle().await;
    let all = entries(&w);
    let told: Vec<(&SubEvent, Option<u32>, Option<&str>)> = all
        .iter()
        .filter_map(|(_, e)| match &e.item {
            Item::Subagent { call, event } if call == "run-1" => {
                Some((event, e.turn, e.parent.as_deref()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(matches!(told[0].0, SubEvent::Started { .. }));
    assert!(matches!(told[1].0, SubEvent::Ended { .. }));
    assert!(told.iter().all(|(_, _, parent)| parent.is_none()));
    assert_eq!(told[0].1, Some(1));
    assert_eq!(told[1].1, Some(1), "the end came in a later turn: {told:?}");
    let later = all
        .iter()
        .filter(|(_, e)| e.parent.is_none() && matches!(e.item, Item::TurnStarted))
        .count();
    assert!(later >= 2);
    w.finish().await;
}
