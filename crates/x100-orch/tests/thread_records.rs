mod common;

use common::*;
use x100_core::id::CredentialRef;
use x100_core::thread::{InputKind, ItemBody, Pos, SubEnd, ThreadItem, ThreadKey, TurnEnd};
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
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: records" }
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
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: charges" }
steps = [
  { usage = { input = 100, output = 10, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-1" },
  { text = "Between." },
  { usage = { input = 100, output = 10, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-1" },
  { usage = { input = 7, output = 1, cache_read = 0, cache_write_short = 0, cache_write_long = 0 }, source = "request-2" },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: replays" }
steps = [
  { run = "echo once", source = "row-9" },
  { run = "echo once", source = "row-9" },
  { run = "echo twice" },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: lifecycle" }
steps = [
  { run = "true" },
  { child = "run-1", start = "Explore", detail = "look around" },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Then end it" }
steps = [
  { child = "run-1", end = "Done in the next turn." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Just chatting" }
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

fn entries(w: &World) -> Vec<(Pos, ThreadItem)> {
    w.store.threads.read_agent(w.lead, None, 10_000).unwrap()
}

async fn follow_lead(w: &World) -> tokio::sync::mpsc::UnboundedReceiver<ThreadItem> {
    w.until("the project lead's connection starts", |s| {
        s.leases().any(|d| d.run.agent == w.lead)
    })
    .await;
    let lease = w
        .state()
        .leases()
        .find(|d| d.run.agent == w.lead)
        .map(|d| d.lease)
        .unwrap();
    let thread = ThreadKey::run(w.lead, lease.run).to_string();
    w.store.threads.follow_thread(&thread, None, &[]).unwrap().1
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_is_recorded_with_its_task_its_input_and_its_thinking_and_a_late_subagent_changes_nothing()
 {
    let (setup, reference) = world_with_secret();
    let w = World::new(setup).await;
    let task = w.send("Start: records").await;
    w.settle().await;
    let all = entries(&w);
    let own: Vec<&(Pos, ThreadItem)> = all
        .iter()
        .filter(|(_, e)| e.parent_call.is_none())
        .collect();
    let lease = all[0].1.lease.unwrap();

    let turn_entries: Vec<_> = own
        .iter()
        .filter(|(_, e)| e.turn == Some(1))
        .map(|(_, e)| e)
        .collect();
    assert!(!turn_entries.is_empty());
    assert!(
        turn_entries
            .iter()
            .all(|e| e.task_id == Some(task) && e.lease == Some(lease))
    );
    assert!(own.iter().any(|(_, e)| {
        matches!(
            e.body,
            ItemBody::Input {
                kind: InputKind::StartPack,
                ..
            }
        ) && e.turn.is_none()
    }));
    assert!(own.iter().any(|(_, e)| {
        matches!(
            e.body,
            ItemBody::Input {
                kind: InputKind::InitialContext,
                ..
            }
        ) && e.turn == Some(1)
    }));

    let at = own
        .iter()
        .position(|(_, e)| matches!(e.body, ItemBody::TurnStarted))
        .unwrap();
    let after_start: Vec<&ItemBody> = own[at + 1..at + 3].iter().map(|(_, e)| &e.body).collect();
    assert!(
        matches!(
            after_start[..],
            [
                ItemBody::Input {
                    kind: InputKind::InitialContext,
                    ..
                },
                ItemBody::Input { text, inbox, .. },
            ] if text.contains("Start: records") && !inbox.is_empty()
        ),
        "the turn's start is followed by the initial context and then the input: {after_start:#?}"
    );

    let thinking: Vec<_> = own
        .iter()
        .filter_map(|(_, e)| match &e.body {
            ItemBody::Thinking { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thinking.len(), 1);
    assert!(thinking[0].contains("Weighing a helper."));
    assert!(thinking[0].contains(&reference.to_string()), "{thinking:?}");

    let said: Vec<_> = own
        .iter()
        .filter_map(|(_, e)| match &e.body {
            ItemBody::Text { text } => Some(text.as_str()),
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
        .filter(|(_, e)| e.parent_call.as_deref() == Some("run-1"))
        .collect();
    let child_text: Vec<&str> = child
        .iter()
        .filter_map(|(_, e)| match &e.body {
            ItemBody::Text { text } => Some(text.as_str()),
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
            .all(|(_, e)| e.turn == Some(1) && e.task_id == Some(task))
    );
    let lifecycle: Vec<&ItemBody> = own
        .iter()
        .map(|(_, e)| &e.body)
        .filter(|body| {
            matches!(body, ItemBody::SubagentStart { call, .. } | ItemBody::SubagentEnd { call, .. } if call == "run-1")
        })
        .collect();
    assert!(
        matches!(
            lifecycle[..],
            [
                ItemBody::SubagentStart {
                    kind: Some(k),
                    description: Some(d),
                    child_run: Some(_),
                    ..
                },
                ItemBody::SubagentEnd {
                    how: SubEnd::Completed { summary: Some(s) },
                    ..
                },
            ] if k == "Explore" && d == "look around" && s == "Done late."
        ),
        "the helper starts and then ends, once each: {lifecycle:#?}"
    );

    let ended_at = all
        .iter()
        .position(|(_, e)| {
            matches!(
                e.body,
                ItemBody::TurnEnded {
                    how: TurnEnd::Completed
                }
            )
        })
        .unwrap();
    let late_at = all
        .iter()
        .position(|(_, e)| matches!(&e.body, ItemBody::Text { text } if text == "Late words, after the turn."))
        .unwrap();
    assert!(late_at > ended_at, "the subagent went on after the turn");
    let of_turn = |kind: &str| {
        all.iter()
            .filter(|(_, e)| {
                e.turn == Some(1) && e.parent_call.is_none() && e.body.kind_name() == kind
            })
            .count()
    };
    assert_eq!(of_turn("turn_ended"), 1);
    assert_eq!(of_turn("usage"), 1);
    let spent = w.state().lease(lease).unwrap().spent;
    assert_eq!(spent.usage.input, 100, "a subagent's words bill nothing");

    let stored = serde_json::to_string(&all).unwrap();
    assert!(!stored.contains(SECRET), "the value reached the transcript");
    assert!(stored.contains(&reference.to_string()));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_turn_on_no_task_names_none_and_still_numbers_its_turn_and_records_its_input() {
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
    assert!(turn.iter().any(
        |e| matches!(&e.body, ItemBody::Input { text, .. } if text.contains("Just chatting"))
    ));
    assert!(
        turn.iter()
            .any(|e| matches!(&e.body, ItemBody::Text { text } if text == "Hello."))
    );
    assert!(turn.iter().all(|e| e.task_id.is_none()), "{turn:#?}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_told_twice_is_charged_once_and_recorded_once_and_heard_once() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    w.send("Start: charges").await;
    let mut heard = follow_lead(&w).await;
    w.settle().await;
    let all = entries(&w);
    let lease = all[0].1.lease.unwrap();
    let usages: Vec<_> = all
        .iter()
        .filter_map(|(_, e)| match &e.body {
            ItemBody::Usage { usage } => Some(usage.input),
            _ => None,
        })
        .collect();
    assert_eq!(usages, [100, 7], "recorded once each");
    assert_eq!(
        w.state().lease(lease).unwrap().spent.usage.input,
        107,
        "charged once each"
    );
    let mut told = Vec::new();
    while let Ok(e) = heard.try_recv() {
        if let ItemBody::Usage { usage } = e.body {
            told.push(usage.input);
        }
    }
    assert_eq!(told, [100, 7], "a follower hears each once");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_and_its_result_told_twice_are_recorded_once_and_heard_once() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    w.send("Start: replays").await;
    let mut heard = follow_lead(&w).await;
    w.settle().await;
    let all = entries(&w);
    let of = |what: fn(&ItemBody) -> bool| all.iter().filter(|(_, e)| what(&e.body)).count();
    assert_eq!(
        of(|i| matches!(i, ItemBody::ToolCall { input, .. } if input["command"] == "echo once")),
        1
    );
    assert_eq!(
        of(|i| matches!(i, ItemBody::ToolResult { output, .. } if output.contains("once"))),
        1
    );
    assert_eq!(
        of(|i| matches!(i, ItemBody::ToolCall { input, .. } if input["command"] == "echo twice")),
        1
    );
    let mut calls = 0;
    while let Ok(e) = heard.try_recv() {
        if matches!(&e.body, ItemBody::ToolCall { input, .. } if input["command"] == "echo once") {
            calls += 1;
        }
    }
    assert_eq!(calls, 1, "a follower hears the call once");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_that_ends_in_a_later_turn_has_its_end_in_the_turn_that_spawned_it() {
    let (setup, _) = world_with_secret();
    let w = World::new(setup).await;
    w.send("Start: lifecycle").await;
    w.settle().await;
    w.say("Then end it").await;
    w.settle().await;
    let all = entries(&w);
    let started: Vec<_> = all
        .iter()
        .filter(|(_, e)| matches!(&e.body, ItemBody::SubagentStart { call, .. } if call == "run-1"))
        .collect();
    let ended: Vec<_> = all
        .iter()
        .filter(|(_, e)| matches!(&e.body, ItemBody::SubagentEnd { call, .. } if call == "run-1"))
        .collect();
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(started[0].1.parent_call.is_none());
    assert!(ended[0].1.parent_call.is_none());
    assert_eq!(started[0].1.turn, Some(1));
    assert_eq!(
        ended[0].1.turn,
        Some(1),
        "the end came in a later turn: {ended:?}"
    );
    w.finish().await;
}
