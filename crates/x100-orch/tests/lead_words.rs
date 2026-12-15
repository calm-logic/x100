mod common;

use common::*;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::Answer;
use x100_core::id::CredentialRef;
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::party::Actor;
use x100_core::run::LeaseState;
use x100_core::thread::{ItemBody, ThreadItem, ThreadKind};
use x100_store::ItemFilter;
use x100_vault::{Redactor, SecretValue};

const SECRET: &str = "tok_live_SENTINEL_0123456789abcdef";

const SCRIPT: &str = r##"
[harness]
name = "fake-words"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "What is it called?" }
steps = [
  { text = "Looking it up." },
  { call = { task = { search = { status = ["open"] } } } },
  { thinking = "The name is in the brief." },
  { text = "It is called Fernleaf." },
  { text = "Two words would be wrong." },
  { usage = { input = 10, output = 5 } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Thanks." }
steps = [{ thinking = "Nothing to say." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "What is the key?" }
steps = [{ text = "It is tok_live_SENTINEL_0123456789abcdef." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "You were cut off" }
steps = [{ text = "The whole answer." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Fall over." }
steps = [{ text = "Half an ans" }, { crash = 3 }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build the waitlist" }
steps = [
  { text = "Handing it out." },
  { call = { delegate = { name = "Tech", task = { new = { title = "Waitlist form", ask = "A form.", attachments = [] } }, effort = "low" } } },
  { text = "Tech is building the form." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n" }
steps = [
  { text = "Tech's own words." },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form is in.", no_evidence = "This test has no browser." } } },
  { text = "Tech's last words." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The form is in." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
  { text = "The waitlist is live on main." },
]
"##;

async fn world() -> World {
    World::new(Setup::new(SCRIPT)).await
}

fn said(w: &World) -> Vec<Message> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::MessageSent(m) if m.route == Route::LeadToBuilder => Some(m),
            _ => None,
        })
        .collect()
}

fn bodies(w: &World) -> Vec<String> {
    said(w).into_iter().map(|m| m.body).collect()
}

fn rows(w: &World, kind: ThreadKind) -> Vec<ThreadItem> {
    let filter = ItemFilter {
        thread_kind: Some(kind),
        ..Default::default()
    };
    let found = w.store.threads.search_items(&filter, 100_000).unwrap();
    found.into_iter().map(|(item, _)| item).collect()
}

fn reminded(log: &[Envelope<ProjectEvent>]) -> bool {
    log.iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered {
                    what: InboxItem::Unanswered { .. },
                    ..
                },
                ..
            }
        )
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_leads_last_words_are_one_message_that_answers_the_builder_with_no_tool_call() {
    let w = world().await;
    let asked = w.say("What is it called?").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        bodies(&w),
        ["It is called Fernleaf.\n\nTwo words would be wrong."],
        "the words before the call and the thinking are no message"
    );
    let message = &said(&w)[0];
    let run = s.agent(w.lead).unwrap().leases[0].run;
    let written = message.written.as_ref().expect("the run wrote it");
    assert_eq!(written.run, run);
    let runs = rows(&w, ThreadKind::Run);
    let named: Vec<&str> = written
        .items
        .iter()
        .map(|id| {
            let row = runs.iter().find(|i| i.item_id == *id).expect("its row");
            match &row.body {
                ItemBody::Text { text } => text.as_str(),
                other => panic!("{other:?}"),
            }
        })
        .collect();
    assert_eq!(
        named,
        ["It is called Fernleaf.", "Two words would be wrong."],
        "the message names the run's own rows"
    );
    let by = w.log().into_iter().find_map(|e| match &e.event {
        ProjectEvent::MessageSent(m) if m.id == message.id => Some(e.by),
        _ => None,
    });
    assert_eq!(by, Some(Actor::Agent(w.lead)));
    assert_eq!(s.message(asked).unwrap().answer, Answer::Handled);
    assert!(!reminded(&w.log()));
    assert_eq!(
        rows(&w, ThreadKind::Lead)
            .iter()
            .filter(|i| matches!(
                &i.body,
                ItemBody::LeadMessage {
                    written: Some(_),
                    ..
                }
            ))
            .count(),
        1,
        "it is in the lead chat's stream once"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_writes_nothing_sends_nothing_and_is_reminded() {
    let w = world().await;
    w.say("Thanks.").await;
    w.until("the project lead is reminded", |_| reminded(&w.log()))
        .await;
    assert_eq!(bodies(&w), Vec::<String>::new());
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_words_before_a_wait_reach_the_builder_and_no_other_agents_words_do() {
    let w = world().await;
    w.send("Build the waitlist").await;
    w.settle().await;
    assert_eq!(
        bodies(&w),
        ["Tech is building the form."],
        "the report on the builder's task is the message, so the words after it are none"
    );
    assert!(
        rows(&w, ThreadKind::Run)
            .iter()
            .any(|i| matches!(&i.body, ItemBody::Text { text } if text == "Tech's last words.")),
        "Tech wrote some"
    );
    let told = |words: &str| {
        rows(&w, ThreadKind::Run)
            .iter()
            .filter(|i| matches!(&i.body, ItemBody::ToolResult { output, .. } if output.contains(words)))
            .map(|i| i.agent_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        told("The builder has your summary"),
        [Some(w.lead)],
        "only the project lead's report is a message to the builder"
    );
    for kind in [ThreadKind::Lead, ThreadKind::Task] {
        for row in rows(&w, kind) {
            assert!(
                !matches!(&row.body, ItemBody::Text { .. }),
                "run prose is never written into another thread: {row:?}"
            );
            assert!(!format!("{:?}", row.body).contains("Tech's"), "{row:?}");
        }
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_before_a_crash_and_the_redone_answer_are_one_message_each() {
    let mut w = world().await;
    let asked = w.say("Fall over.").await;
    w.until("the next connection answers", |_| said(&w).len() == 2)
        .await;
    w.settle().await;
    let s = w.state();
    assert!(
        s.agent(w.lead)
            .unwrap()
            .leases
            .iter()
            .any(|l| matches!(s.lease(*l).unwrap().state, LeaseState::Failed(_))),
        "the first connection fell over after it wrote"
    );
    assert_eq!(bodies(&w), ["Half an ans", "The whole answer."]);
    assert_eq!(s.message(asked).unwrap().answer, Answer::Handled);
    let before = said(&w);
    w.restart().await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Half an ans", "The whole answer."]);
    assert_eq!(said(&w), before, "a restart adds none");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_the_lead_writes_is_not_in_its_message() {
    let secret = SecretValue::from(SECRET);
    let mut setup = Setup::new(SCRIPT);
    setup.redactor = Redactor::for_values(&[(CredentialRef::from_u128(7), &secret)]);
    let w = World::new(setup).await;
    w.say("What is the key?").await;
    w.settle().await;
    let [body] = &bodies(&w)[..] else {
        panic!("{:?}", bodies(&w))
    };
    assert!(
        body.starts_with("It is ") && !body.contains(SECRET),
        "{body}"
    );
    w.finish().await;
}
