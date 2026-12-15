mod common;

use common::*;
use x100_core::control::StopTarget;
use x100_core::event::ProjectEvent;
use x100_core::message::Message;
use x100_core::thread::{ItemBody, ThreadItem, ThreadKind};
use x100_core::time::Clock;
use x100_store::ItemFilter;

const HARNESS: &str = r##"
[harness]
name = "fake-lead"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Tech\n" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form is in.", no_evidence = "This test has no browser." } } },
]
"##;

const TELL: &str = r#"{ call = { delegate = { name = "Tech", task = { new = { title = "Waitlist form", ask = "A form.", attachments = [] } }, effort = "low" } } }"#;
const WAIT: &str = r#"{ call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } }"#;
const ASK: &str = r#"{ call = { ask = { text = "Blue or green?", header = "Colour", options = [{ label = "Blue", description = "Calm" }, { label = "Green", description = "Fresh" }] } } }"#;
const LOOK: &str = r#"{ call = { task = { search = { status = ["open"] } } } }"#;
const REPORT: &str = r#"{ call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } }"#;

fn on(input: &str, steps: &[&str]) -> String {
    let steps = steps.join(",\n  ");
    format!(
        "\n[[turn]]\nwhen = {{ start_pack_contains = \"NAME: Lead\\n\", input_contains = \"{input}\" }}\nsteps = [\n  {steps}\n]\n"
    )
}

fn say(words: &str) -> String {
    format!("{{ text = \"{words}\" }}")
}

async fn world(turns: &[String]) -> World {
    let script = format!("{HARNESS}{}", turns.concat());
    World::new(Setup::new(&script)).await
}

fn said(w: &World) -> Vec<Message> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::MessageSent(m) if m.written.is_some() => Some(m),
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

async fn wrote(w: &World, words: &str) -> ThreadItem {
    for _ in 0..500 {
        let found = rows(w, ThreadKind::Run)
            .into_iter()
            .find(|r| matches!(&r.body, ItemBody::Text { text } if text == words));
        if let Some(row) = found {
            return row;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the project lead never wrote {words:?}");
}

fn told_after_reports(w: &World) -> Vec<String> {
    rows(w, ThreadKind::Run)
        .into_iter()
        .filter(|r| r.agent_id == Some(w.lead))
        .filter_map(|r| match r.body {
            ItemBody::ToolResult { output, .. } if output.contains("\"next\"") => Some(output),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_is_a_message_whatever_calls_come_after_it() {
    let answer = say("Blue it is: the header and the links are blue now.");
    for (after, calls) in [
        ("a look at the tasks", vec![LOOK]),
        ("a question", vec![ASK]),
        ("nothing", vec![]),
        ("a look and a question", vec![LOOK, ASK]),
    ] {
        let first = say("Looking at the header.");
        let mut steps = vec![first.as_str(), LOOK, answer.as_str()];
        steps.extend(calls);
        let w = world(&[on("Make it blue.", &steps)]).await;
        w.say("Make it blue.").await;
        w.settle().await;
        assert_eq!(
            bodies(&w),
            ["Blue it is: the header and the links are blue now."],
            "followed by {after}"
        );
        w.orch.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_before_new_work_and_a_wait_is_a_message() {
    let w = world(&[
        on(
            "Build the waitlist",
            &[&say("I will start with the form."), TELL, LOOK, WAIT],
        ),
        on("The form is in.", &[REPORT]),
    ])
    .await;
    w.send("Build the waitlist").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["I will start with the form."]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closing_line_after_the_report_on_the_builders_task_is_no_second_message() {
    let w = world(&[
        on(
            "Build the waitlist",
            &[&say("Tech is building the form."), TELL, WAIT],
        ),
        on(
            "The form is in.",
            &[
                REPORT,
                &say("Completed and reported T-001 (Build the waitlist) with Preview live at http://127.0.0.1:4173."),
            ],
        ),
    ])
    .await;
    w.send("Build the waitlist").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Tech is building the form."]);
    let told = told_after_reports(&w);
    let last = told.last().expect("the report was answered");
    assert!(
        last.contains("The builder has your summary") && !last.contains("should hear of"),
        "{last}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_report_left_unanswered_is_answered_after_it() {
    let w = world(&[
        on("Build the waitlist", &[&say("The form comes first."), WAIT]),
        on(
            "Does it work on a phone?",
            &[REPORT, &say("Yes, it works on a phone.")],
        ),
    ])
    .await;
    w.send("Build the waitlist").await;
    w.until("the project lead waits", |s| {
        s.agent(w.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    w.say("Does it work on a phone?").await;
    w.settle().await;
    assert_eq!(
        bodies(&w),
        ["The form comes first.", "Yes, it works on a phone."]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_new_makes_no_message_of_what_is_written_next() {
    let w = world(&[
        on(
            "Build the waitlist",
            &[
                &say("Tech is building the form."),
                r#"{ call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } } }"#,
            ],
        ),
        on(
            "neither reported nor waited on",
            &[
                &say("Platformer Core Build (T-002) is actively addressing the review feedback. Waiting on the inbox for its updated review verdict."),
                WAIT,
            ],
        ),
    ])
    .await;
    w.send("Build the waitlist").await;
    w.until("the reminded project lead waits", |s| {
        s.agent(w.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    assert_eq!(bodies(&w), ["Tech is building the form."]);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reflection_sends_the_builder_nothing() {
    let w = world(&[on(
        "Reflection: ",
        &[
            &say("Reading the log."),
            r#"{ call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Nothing to change." } } }"#,
            &say("Completed reflection T-001: committed project skill slow-checks and reported the reflection task completed."),
        ],
    )])
    .await;
    w.orch.reflect(w.project).await.unwrap();
    w.until("the reflection is over", |s| {
        !s.reflections().is_empty() && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_eq!(bodies(&w), Vec::<String>::new());
    let told = told_after_reports(&w);
    assert!(told.iter().all(|t| !t.contains("builder")), "{told:?}");
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_in_words_is_words_and_opens_no_card() {
    let w = world(&[on(
        "Make it blue.",
        &[&say("Which blue do you mean, the dark one?")],
    )])
    .await;
    w.say("Make it blue.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Which blue do you mean, the dark one?"]);
    assert_eq!(w.state().open_questions().count(), 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_has_the_place_and_the_time_of_the_words_it_was_written_as() {
    let w = world(&[
        on(
            "Make it blue.",
            &[&say("Blue it is."), r#"{ sleep_ms = 1500 }"#],
        ),
        on("And the footer?", &[&say("The footer too.")]),
    ])
    .await;
    w.say("Make it blue.").await;
    let row = wrote(&w, "Blue it is.").await;
    w.clock_to(w.clock.now() + std::time::Duration::from_secs(5))
        .await;
    let later = w.say("And the footer?").await;
    w.clock_to(w.clock.now() + std::time::Duration::from_secs(5))
        .await;
    w.until("both are answered", |_| said(&w).len() == 2).await;
    let s = w.state();
    let first = s.message(said(&w)[0].id).unwrap();
    assert_eq!(first.at, row.at);
    let chat: Vec<_> = s
        .chat()
        .iter()
        .filter_map(|c| match c.item {
            x100_core::fold::ChatItem::Message(m) => Some(m),
            _ => None,
        })
        .collect();
    let place = |m| chat.iter().position(|c| *c == m).unwrap();
    assert!(place(first.message.id) < place(later), "{chat:?}");
    let row = rows(&w, ThreadKind::Lead)
        .into_iter()
        .find(|r| r.item_id == format!("message:{}", first.message.id))
        .unwrap();
    assert_eq!(row.at, first.at);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whole_words_before_a_failure_are_a_message_and_the_redo_is_shown_them() {
    let w = world(&[
        on("You were cut off", &[&say("And the footer is blue too.")]),
        on("Make it blue.", &[&say("Blue it is."), r#"{ crash = 3 }"#]),
    ])
    .await;
    w.say("Make it blue.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Blue it is.", "And the footer is blue too."]);
    let redo = *w.starts().last().unwrap();
    let pack = w.start_pack(redo).expect("the redo has a start pack");
    assert!(pack.contains("You: Blue it is."), "{pack}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_providers_notice_is_not_the_leads_words() {
    let notice = "Your account has run out of credit.";
    let w = world(&[
        on("You were cut off", &[&say("Blue it is.")]),
        on(
            "Make it blue.",
            &[
                &say(notice),
                r#"{ fail = "run", detail = "Your account has run out of credit." }"#,
            ],
        ),
    ])
    .await;
    w.say("Make it blue.").await;
    w.until("the redo answers", |_| !said(&w).is_empty()).await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.orch.shutdown().await;
}

const LONG: &str = "{ sleep_ms = 60000 }";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_before_the_daemon_dies_are_a_message() {
    let mut w = world(&[on("Make it blue.", &[&say("Blue it is."), LONG])]).await;
    w.say("Make it blue.").await;
    wrote(&w, "Blue it is.").await;
    w.crash().await;
    w.until("the words are a message", |_| !said(&w).is_empty())
        .await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_before_the_builder_stops_the_lead_are_a_message() {
    let w = world(&[on("Make it blue.", &[&say("Blue it is."), LONG])]).await;
    w.say("Make it blue.").await;
    wrote(&w, "Blue it is.").await;
    w.orch
        .stop(w.project, StopTarget::Agent(w.lead))
        .await
        .unwrap();
    w.until("the words are a message", |_| !said(&w).is_empty())
        .await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.orch.shutdown().await;
}
