mod common;

use common::*;
use x100_core::action::Request;
use x100_core::action::{ActionState, AskMeAbout, Decision, Risk};
use x100_core::control::StopTarget;
use x100_core::event::ProjectEvent;
use x100_core::fold::{Answer, LeaseRecord, ProjectState};
use x100_core::id::AgentId;
use x100_core::message::{Message, Route};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::LeaseState;
use x100_core::task::TaskState;
use x100_core::thread::{InputKind, ItemBody, ThreadItem, ThreadKind};
use x100_core::time::Clock;
use x100_core::tool::ToolCall;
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
const START_THREAD: &str =
    r#"{ call = { start_thread = { title = "Launch timing", body = "The venue moved." } } }"#;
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

fn script_of(turns: &[String]) -> String {
    format!("{HARNESS}{}", turns.concat())
}

async fn world(turns: &[String]) -> World {
    World::new(Setup::new(&script_of(turns))).await
}

fn held_script(turns: &[String]) -> String {
    let harness = HARNESS.replace(
        "name = \"fake-lead\"",
        "name = \"fake-lead\"\nsupports = { holds_calls = true }",
    );
    format!("{harness}{}", turns.concat())
}

async fn held_world(turns: &[String]) -> World {
    let script = held_script(turns);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    World::new(setup).await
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

fn tool_guidance(w: &World) -> Vec<String> {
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
async fn starting_a_thread_leaves_the_existing_question_open_and_starts_no_turn() {
    let w = world(&[
        on("Pick a colour.", &[ASK, START_THREAD]),
        on("When is the launch?", &[&say("Next Friday.")]),
    ])
    .await;
    w.say("Pick a colour.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(s.conversations().len(), 2);
    assert_eq!(s.open_questions().count(), 1);
    assert_eq!(s.leases().map(|l| l.turns).sum::<u32>(), 1);
    assert_eq!(
        s.messages()
            .filter(|m| m.message.route == Route::BuilderToLead)
            .count(),
        1
    );
    let opening = s
        .messages()
        .find(|m| m.message.body.starts_with("Launch timing\n"))
        .unwrap();
    assert_eq!(opening.message.route, Route::DaemonToBuilder);
    assert_eq!(opening.message.thread, Some(opening.message.id));
    assert_eq!(
        opening.message.body,
        format!("Launch timing\nFrom Lead ({})\n\nThe venue moved.", w.lead)
    );
    w.orch
        .send_chat_in(
            w.project,
            "When is the launch?".into(),
            vec![],
            None,
            None,
            Some(s.message_target(opening.message.id)),
        )
        .await
        .unwrap();
    w.settle().await;
    let deliveries = inputs(&w);
    let reply = deliveries
        .iter()
        .find(|text| text.contains("When is the launch?"))
        .unwrap();
    assert_eq!(reply.matches("Launch timing").count(), 1);
    assert_eq!(reply.matches("The venue moved.").count(), 1);
    assert_eq!(w.state().open_questions().count(), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_thread_opens_once_on_approval_and_never_on_denial() {
    for (level, decision, expected, count) in [
        (
            AskMeAbout::MediumAndUp,
            Decision::Approved,
            ActionState::CarriedOut,
            2,
        ),
        (
            AskMeAbout::EveryDecision,
            Decision::Denied,
            ActionState::Denied,
            1,
        ),
    ] {
        let w = world(&[
            on(
                "Discuss the launch.",
                &[START_THREAD, &say("I requested a new thread.")],
            ),
            on("Your held action was", &[&say("Decision received.")]),
        ])
        .await;
        w.store
            .log
            .append(
                Actor::Builder,
                ProjectEvent::SettingChanged(SettingChange::AskMeAbout(level)),
            )
            .unwrap();
        w.say("Discuss the launch.").await;
        w.settle().await;
        let before = w.state();
        assert_eq!(before.conversations().len(), 1);
        let held = before
            .held_actions()
            .find(|a| {
                matches!(
                    &a.action.request,
                    Request::Tool {
                        call: ToolCall::StartThread { .. },
                        ..
                    }
                )
            })
            .expect("the opening waits for the builder");
        assert_eq!(held.classification.as_ref().unwrap().risk, Risk::Medium);
        let id = held.action.id;
        w.orch.decide(w.project, id, decision).await.unwrap();
        w.settle().await;
        assert!(
            w.orch
                .decide(w.project, id, Decision::Approved)
                .await
                .is_err()
        );
        let after = w.state();
        assert_eq!(after.action(id).unwrap().state, expected);
        assert_eq!(after.conversations().len(), count);
        assert_eq!(
            after
                .messages()
                .filter(|m| m.message.body.starts_with("Launch timing\n"))
                .count(),
            count - 1
        );
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asking_once_returns_the_visible_card_id_and_waits_for_the_builders_choice() {
    let w = world(&[
        on("Pick a colour.", &[ASK]),
        on("Green", &[&say("I will use green.")]),
    ])
    .await;
    w.say("Pick a colour.").await;
    w.settle().await;
    let state = w.state();
    let questions: Vec<_> = state.open_questions().collect();
    assert_eq!(questions.len(), 1);
    let id = questions[0].message.id;
    let replies = tool_guidance(&w);
    assert_eq!(replies.len(), 1);
    let result: serde_json::Value = serde_json::from_str(&replies[0]).unwrap();
    assert_eq!(result["message"], serde_json::json!(id));
    assert!(
        result["next"]
            .as_str()
            .unwrap()
            .contains("Do not repeat it in prose")
    );
    assert!(said(&w).is_empty());
    w.orch
        .send_chat(w.project, "Green".into(), vec![], Some(id))
        .await
        .unwrap();
    w.settle().await;
    assert_eq!(w.state().open_questions().count(), 0);
    assert_eq!(bodies(&w), ["I will use green."]);
    w.orch.shutdown().await;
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
    let told = tool_guidance(&w);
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
    let told = tool_guidance(&w);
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
    assert!(s.chat().is_sorted_by_key(|entry| entry.seq));
    let lead_row = |m| {
        rows(&w, ThreadKind::Lead)
            .into_iter()
            .find(|r| r.item_id == format!("message:{m}"))
            .unwrap()
    };
    let next = lead_row(later);
    assert!(
        row.after < next.after,
        "the answer stands above what came later"
    );
    assert!(first.message.written.as_ref().unwrap().after < next.after);
    let row = lead_row(first.message.id);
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
    let pack = w.initial_context(redo).expect("the redo has a start pack");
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

const HIDDEN_WAIT: &str = r#"{ call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } }, shown = "nothing" }"#;
const LATE_WAIT_ROW: &str = r#"{ ask = "mcp__x100__wait", input = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } }"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_read_late_do_not_answer_what_reached_the_lead_after_them() {
    let w = held_world(&[
        on("Build the waitlist", &[HIDDEN_WAIT]),
        on(
            "What colour is the footer?",
            &[
                &say("I will start with the form."),
                LATE_WAIT_ROW,
                &say("The footer is blue."),
                WAIT,
            ],
        ),
    ])
    .await;
    w.send("Build the waitlist").await;
    w.until("the project lead waits", |s| {
        s.agent(w.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    let asked = w.say("What colour is the footer?").await;
    w.until("the second answer is written", |_| {
        bodies(&w).iter().any(|b| b == "The footer is blue.")
    })
    .await;
    assert_eq!(
        bodies(&w),
        ["I will start with the form.", "The footer is blue."]
    );
    let first = said(&w)[0].id;
    let log = w.log();
    let sent = |m| {
        log.iter()
            .position(|e| matches!(&e.event, ProjectEvent::MessageSent(s) if s.id == m))
            .unwrap()
    };
    let until_first = ProjectState::fold(&log[..=sent(first)]).unwrap();
    assert_eq!(
        until_first.message(asked).unwrap().answer,
        Answer::Read,
        "the first words were written before the question came"
    );
    w.orch.shutdown().await;
}

fn working(s: &ProjectState, lead: AgentId) -> Option<&LeaseRecord> {
    s.live_leases()
        .find(|d| d.run.agent == lead && d.state == LeaseState::Running && d.receipts.accepted)
}

async fn add_rows(w: &World, bodies: Vec<ItemBody>) {
    let s = w.state();
    let lease = working(&s, w.lead).expect("the project lead works");
    let key = x100_core::thread::ThreadKey::run(w.lead, lease.lease.run);
    for (n, body) in bodies.into_iter().enumerate() {
        let id = format!("test:{n}");
        let mut row = x100_core::thread::NewThreadItem::for_run(
            &key,
            lease.lease,
            lease.lease.run,
            id,
            w.clock.now(),
            body,
        );
        row.turn = Some(lease.turns);
        w.store.threads.upsert(row).unwrap();
    }
}

fn a_call(name: &str, n: usize) -> ItemBody {
    ItemBody::ToolCall {
        call: format!("test-call-{n}"),
        name: name.into(),
        input: serde_json::Value::Null,
    }
}

async fn after_a_crash_with(rows: Vec<ItemBody>) -> Vec<String> {
    let mut w = world(&[on(
        "Make it blue.",
        &["{ sleep_ms = 1 }", "{ stall = true }"],
    )])
    .await;
    w.say("Make it blue.").await;
    w.until("the project lead works", |s| working(s, w.lead).is_some())
        .await;
    add_rows(&w, rows).await;
    w.crash().await;
    w.rescript(&script_of(&[on(
        "Make it blue.",
        &[&say("It is blue now.")],
    )]));
    w.settle().await;
    let after = bodies(&w);
    w.orch.shutdown().await;
    after
}

fn blue() -> ItemBody {
    ItemBody::Text {
        text: "Blue it is.".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_between_a_wait_and_its_message_loses_no_words_and_sends_them_once() {
    let rows = vec![blue(), a_call("mcp__x100__wait", 0)];
    assert_eq!(
        after_a_crash_with(rows).await,
        ["Blue it is.", "It is blue now."]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_long_after_an_answer_finds_all_of_it() {
    let rows = [
        blue(),
        ItemBody::Text {
            text: "Dark blue.".into(),
        },
    ]
    .into_iter()
    .chain((0..1_100).map(|n| a_call("Read", n)))
    .collect();
    assert_eq!(
        after_a_crash_with(rows).await,
        ["Blue it is.\n\nDark blue.", "It is blue now."]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redo_that_says_the_same_again_sends_it_once() {
    let mut w = world(&[on(
        "Make it blue.",
        &[&say("Blue it is."), "{ sleep_ms = 1500 }"],
    )])
    .await;
    w.say("Make it blue.").await;
    wrote(&w, "Blue it is.").await;
    w.crash().await;
    w.settle().await;
    let written = rows(&w, ThreadKind::Run)
        .iter()
        .filter(|r| matches!(&r.body, ItemBody::Text { text } if text == "Blue it is."))
        .count();
    assert_eq!(written, 2, "the redo wrote it again");
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_words_to_two_messages_are_two_answers() {
    let w = world(&[
        on("Make it blue.", &["{ sleep_ms = 700 }", &say("Done.")]),
        on("Make it bold.", &[&say("Done.")]),
    ])
    .await;
    let first = w.say("Make it blue.").await;
    w.until("the first turn runs", |s| {
        s.message(first).is_some_and(|m| m.answer == Answer::Read)
    })
    .await;
    w.say("Make it bold.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Done.", "Done."]);
    w.orch.shutdown().await;
}

const REFLECTED: &str = r#"{ call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Nothing to change." } } }"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reflection_cut_off_after_its_report_sends_the_builder_nothing_when_redone() {
    let w = world(&[
        on("You were cut off", &[&say("Completed reflection T-001.")]),
        on("Reflection: ", &[REFLECTED, "{ crash = 3 }"]),
    ])
    .await;
    w.orch.reflect(w.project).await.unwrap();
    wrote(&w, "Completed reflection T-001.").await;
    w.settle().await;
    assert_eq!(bodies(&w), Vec::<String>::new());
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_unreported_reflection_wrote_is_in_no_chat_entry() {
    let turn = on("", &[&say("Private: the cache skill is wrong.")]);
    let w = world(&[turn.replace("steps = [", "repeat = true\nsteps = [")]).await;
    w.orch.reflect(w.project).await.unwrap();
    w.until("the reflection is given up", |s| {
        !s.reflections().is_empty() && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    let state = w.state();
    let task = state.reflections()[0].reflection.task;
    let report = state.task(task).unwrap().state.report().unwrap();
    assert!(
        report.summary.contains("stopped 3 times in a row"),
        "{report:?}"
    );
    assert!(!report.summary.contains("Private"), "{report:?}");
    assert!(state.chat().is_empty(), "{:?}", state.chat());
    assert_nothing_private(&w);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_wait_that_returns_nothing_leaves_nothing_to_say() {
    let w = held_world(&[on(
        "Build the waitlist",
        &[WAIT, &say("Nothing yet, waiting again."), WAIT],
    )])
    .await;
    w.send("Build the waitlist").await;
    w.until("the project lead waits", |s| {
        s.agent(w.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    w.clock_to(w.clock.now() + x100_orch::WAIT_HOLD + std::time::Duration::from_secs(1))
        .await;
    wrote(&w, "Nothing yet, waiting again.").await;
    w.until("it waits again", |s| {
        s.actions()
            .filter(|a| {
                matches!(
                    &a.action.request,
                    Request::Tool {
                        call: ToolCall::Wait { .. },
                        ..
                    }
                )
            })
            .count()
            == 2
    })
    .await;
    assert_eq!(bodies(&w), Vec::<String>::new());
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_that_was_refused_does_not_swallow_the_answer_after_it() {
    let refused = r#"{ call = { wait = { task = "tsk_00000000000000000000000001", progress = { note = "Waiting.", done = 10 } } } }"#;
    let w = world(&[on("Make it blue.", &[refused, &say("Blue it is.")])]).await;
    w.say("Make it blue.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_before_a_wait_that_was_refused_are_not_the_message_the_answer_is() {
    let refused = r#"{ call = { wait = { task = "tsk_00000000000000000000000001", progress = { note = "Waiting.", done = 10 } } } }"#;
    let steps = [&say("Checking."), refused, &say("Blue it is.")];
    let w = world(&[on("Make it blue.", &steps)]).await;
    w.say("Make it blue.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    w.orch.shutdown().await;
}

const GONE_ON: &str = r#"{ text = "Gone on." }"#;

async fn goes_on_after_waits(w: &World, count: usize) {
    w.until("the project lead waits again", |s| {
        let waits = s.actions().filter(|a| {
            let Request::Tool { call, .. } = &a.action.request else {
                return false;
            };
            a.state == ActionState::CarriedOut && matches!(call, ToolCall::Wait { .. })
        });
        waits.count() == count
    })
    .await;
    w.say("Go on.").await;
    wrote(w, "Gone on.").await;
    let repeated = rows(w, ThreadKind::Run)
        .into_iter()
        .filter(|row| matches!(&row.body, ItemBody::Text { text } if text == "Blue it is."))
        .count();
    assert_eq!(repeated, 2, "the same answer was written on both attempts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redo_that_gives_the_first_of_two_answers_again_sends_it_once() {
    let first = say("Blue it is.");
    let second = say("And bold.");
    let mut w = held_world(&[on(
        "Build the waitlist",
        &[&first, WAIT, &second, WAIT, LONG],
    )])
    .await;
    w.send("Build the waitlist").await;
    w.until("the project lead waits", |s| {
        s.agent(w.lead).is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    w.say("And make it bold.").await;
    w.until("the second answer is sent", |_| said(&w).len() == 2)
        .await;
    w.rescript(&held_script(&[on(
        "Build the waitlist",
        &[&first, WAIT, GONE_ON, LONG],
    )]));
    w.crash().await;
    goes_on_after_waits(&w, 3).await;
    assert_eq!(bodies(&w), ["Blue it is.", "And bold."]);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_redo_that_repeats_the_first_answer_sends_it_once() {
    let first = say("Blue it is.");
    let second = say("It is blue now.");
    let turn = |steps: &[&str]| held_script(&[on("Build the waitlist", steps)]);
    let mut w = held_world(&[on("Build the waitlist", &[&first, WAIT, LONG])]).await;
    w.send("Build the waitlist").await;
    w.until("the first answer is sent", |_| said(&w).len() == 1)
        .await;
    w.rescript(&turn(&[&second, WAIT, LONG]));
    w.crash().await;
    w.until("the second answer is sent", |_| said(&w).len() == 2)
        .await;
    w.rescript(&turn(&[&first, WAIT, GONE_ON, LONG]));
    w.crash().await;
    goes_on_after_waits(&w, 3).await;
    assert_eq!(bodies(&w), ["Blue it is.", "It is blue now."]);
    w.orch.shutdown().await;
}

fn private(words: &str) -> String {
    say(&format!("Private: {words}"))
}

fn assert_nothing_private(w: &World) {
    let chat = format!("{:?}", w.state().chat());
    assert!(!chat.contains("Private"), "{chat}");
    assert!(!chat.contains("Nothing to change."), "{chat}");
    for row in rows(w, ThreadKind::Lead) {
        let shown = format!("{:?}", row.body);
        assert!(!shown.contains("Private"), "{row:?}");
        assert!(!shown.contains("Nothing to change."), "{row:?}");
    }
    let log = format!("{:?}", w.log());
    assert!(!log.contains("Private"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_approval_of_a_reflections_report_lets_nothing_private_out() {
    let w = world(&[
        on(
            "Your held action was",
            &[&private("the cache skill is wrong.")],
        ),
        on("Reflection: ", &[REFLECTED]),
    ])
    .await;
    let every = SettingChange::AskMeAbout(AskMeAbout::EveryDecision);
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(every))
        .unwrap();
    w.orch.reflect(w.project).await.unwrap();
    w.until("the report is held", |s| s.held_actions().next().is_some())
        .await;
    let held = w.state().held_actions().next().unwrap().action.id;
    w.orch
        .decide(w.project, held, Decision::Approved)
        .await
        .unwrap();
    wrote(&w, "Private: the cache skill is wrong.").await;
    w.settle().await;
    assert_nothing_private(&w);
    w.orch.shutdown().await;
}

fn inputs(w: &World) -> Vec<String> {
    let found = rows(w, ThreadKind::Run).into_iter();
    found
        .filter(|r| r.agent_id == Some(w.lead))
        .filter_map(|r| match r.body {
            ItemBody::Input { kind, text, .. } if kind != InputKind::InitialContext => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_builder_brief_reaches_the_lead_once_in_the_turn_input() {
    let title = "Cloud Skipper";
    let brief = "Cloud Skipper\n\nGlide through the island arches.";
    let w = world(&[on(title, &[&say("Building the course.")])]).await;
    let message = w.say(brief).await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Building the course."]);
    let run = rows(&w, ThreadKind::Run);
    let initial = run
        .iter()
        .find_map(|r| match &r.body {
            ItemBody::Input {
                kind: InputKind::InitialContext,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .expect("the first turn starts a connection");
    assert!(!initial.contains(title), "the start pack repeats the brief");
    let mut count = 0;
    for row in &run {
        if let ItemBody::Input { text, inbox, .. } = &row.body
            && text.contains(title)
        {
            assert_eq!(inbox.len(), 1);
            assert_eq!(text.matches(brief).count(), 1);
            assert!(text.contains(&format!("Message: {message}")));
            count += text.matches(title).count();
        }
    }
    assert_eq!(count, 1);
    w.orch.shutdown().await;
}

async fn reflects_behind_a_message(w: &World, words: &str) {
    w.say("Say hello.").await;
    w.until("the project lead works", |s| working(s, w.lead).is_some())
        .await;
    w.say(words).await;
    w.orch.reflect(w.project).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_redone_beside_a_reflection_never_shares_its_turn() {
    let w = world(&[
        on("You were cut off", &[&say("Blue it is.")]),
        on("Say hello.", &["{ sleep_ms = 1500 }", &say("Hello.")]),
        on("Make it blue.", &[&say("Blue it is."), "{ crash = 3 }"]),
        on(
            "Reflection: ",
            &[&private("the cache skill is wrong."), REFLECTED],
        ),
    ])
    .await;
    reflects_behind_a_message(&w, "Make it blue.").await;
    w.until("the reflection is over", |s| {
        !s.reflections().is_empty() && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_eq!(bodies(&w), ["Hello.", "Blue it is."]);
    assert_nothing_private(&w);
    let all = rows(&w, ThreadKind::Run);
    let inputs = inputs(&w);
    let with = |text: &str| inputs.iter().filter(|i| i.contains(text)).count();
    assert!(with("Make it blue.") >= 2, "{inputs:#?}");
    assert!(with("Reflection: ") >= 1, "{inputs:#?}");
    let mixed = |i: &String| i.contains("Make it blue.") && i.contains("Reflection: ");
    assert!(!inputs.iter().any(mixed), "{inputs:#?}");
    let started_on_the_message = |r: &ThreadItem| {
        let same = |o: &&ThreadItem| o.lease == r.lease && o.turn == r.turn;
        all.iter().filter(same).any(|o| {
            matches!(&o.body, ItemBody::Input { kind, text, .. }
                if *kind != InputKind::InitialContext && text.contains("Make it blue."))
        })
    };
    let first: Vec<&String> = all
        .iter()
        .filter_map(|r| match &r.body {
            ItemBody::Input { kind, text, .. } if *kind == InputKind::InitialContext => {
                started_on_the_message(r).then_some(text)
            }
            _ => None,
        })
        .collect();
    assert!(!first.is_empty(), "the redo starts a connection");
    assert!(
        !first.iter().any(|t| t.contains("Reflection: ")),
        "{first:#?}"
    );
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_before_the_report_on_a_reflection_is_sent_and_the_words_after_it_are_not() {
    let w = world(&[
        on(
            "Make it blue.",
            &[&say("Blue it is."), REPORT, &private("reflected.")],
        ),
        on(
            "Reflection: ",
            &["{ sleep_ms = 1500 }", &private("looking back.")],
        ),
        on(
            "neither reported nor waited on",
            &[&private("done already.")],
        ),
    ])
    .await;
    w.orch.reflect(w.project).await.unwrap();
    w.until("the project lead reflects", |s| {
        s.open_reflection().is_some() && working(s, w.lead).is_some()
    })
    .await;
    w.say("Make it blue.").await;
    wrote(&w, "Private: reflected.").await;
    w.settle().await;
    assert_eq!(bodies(&w), ["Blue it is."]);
    assert_nothing_private(&w);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_reflection_has_no_report_in_the_lead_chat() {
    let w = world(&[on("Reflection: ", &[REFLECTED])]).await;
    w.orch.reflect(w.project).await.unwrap();
    w.until("the reflection is over", |s| {
        !s.reflections().is_empty() && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_nothing_private(&w);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_given_up_while_reflecting_says_nothing_of_the_reflection() {
    let turn = on("", &[&private("the cache skill is wrong.")]);
    let w = world(&[
        on(
            "Build the waitlist",
            &["{ sleep_ms = 700 }", &say("On it.")],
        ),
        turn.replace("steps = [", "repeat = true\nsteps = ["),
    ])
    .await;
    let task = w.send("Build the waitlist").await;
    w.orch.reflect(w.project).await.unwrap();
    w.until("the task is given up", |s| {
        let open = |t: &TaskState| matches!(t, TaskState::Pending(_) | TaskState::InProgress(_));
        s.task(task).is_some_and(|t| !open(&t.state))
    })
    .await;
    assert_nothing_private(&w);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_keeps_the_words_that_came_with_it() {
    let words: Vec<String> = (0..40).map(|n| format!("Line {n}.")).collect();
    let mut steps: Vec<String> = words.iter().map(|w| say(w)).collect();
    steps.push(LONG.into());
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    let w = world(&[on("Make it blue.", &steps)]).await;
    w.say("Make it blue.").await;
    wrote(&w, "Line 0.").await;
    w.orch
        .stop(w.project, StopTarget::Agent(w.lead))
        .await
        .unwrap();
    w.until("the words are a message", |_| !said(&w).is_empty())
        .await;
    assert_eq!(bodies(&w), [words.join("\n\n")]);
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_conversations_route_questions_and_answers_back_to_their_own_thread() {
    use x100_core::message::ChatTarget::{New, Primary, Thread};
    let w = world(&[
        on("A plain opening.", &[&say("First response.")]),
        on("Pick a colour.", &[ASK]),
        on("Continue the original.", &[&say("Still in the original.")]),
        on("Green", &[&say("I will use green.")]),
    ])
    .await;
    assert!(w.state().conversations().is_empty());
    let first = w.say("A plain opening.").await;
    w.settle().await;
    let second = w
        .orch
        .send_chat_in(
            w.project,
            "Pick a colour.".into(),
            vec![],
            None,
            None,
            Some(New),
        )
        .await
        .unwrap()
        .message;
    w.settle().await;
    let state = w.state();
    let q = state
        .open_questions()
        .next()
        .expect("a question")
        .message
        .id;
    let threads = state.conversations();
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].target, Primary);
    assert_eq!(threads[1].target, Thread(second));
    assert_eq!(threads[1].title, "Pick a colour.");
    let opening = inputs(&w)
        .into_iter()
        .find(|t| t.contains(&format!("Message: {second}")))
        .unwrap();
    assert_eq!(opening.matches("Pick a colour.").count(), 1);
    assert_eq!(state.message_target(q), Thread(second));
    let stored = serde_json::to_vec(&state).unwrap();
    assert_eq!(
        serde_json::from_slice::<ProjectState>(&stored).unwrap(),
        state
    );
    for target in [Primary, New, Thread(first), Thread(q)] {
        assert!(
            w.orch
                .send_chat_in(
                    w.project,
                    "Green".into(),
                    vec![],
                    Some(q),
                    None,
                    Some(target)
                )
                .await
                .is_err()
        );
    }
    assert!(
        w.orch
            .send_chat_in(
                w.project,
                "Wrong destination".into(),
                vec![],
                None,
                None,
                Some(Thread(first))
            )
            .await
            .is_err()
    );
    assert_eq!(w.state().chat().len(), state.chat().len());
    w.say("Continue the original.").await;
    w.settle().await;
    assert_eq!(w.state().open_questions().count(), 1);
    let answer = w
        .orch
        .send_chat(w.project, "Green".into(), vec![], Some(q))
        .await
        .unwrap();
    w.settle().await;
    let state = w.state();
    assert_eq!(state.message_target(answer.message), Thread(second));
    let rows = rows(&w, ThreadKind::Run);
    let input = rows
        .iter()
        .rev()
        .find_map(|row| match &row.body {
            ItemBody::Input { kind, text, .. }
                if *kind != x100_core::thread::InputKind::InitialContext
                    && text.contains("Green") =>
            {
                Some(text)
            }
            _ => None,
        })
        .expect("the lead read the reply");
    assert_eq!(input.matches("Blue or green?").count(), 1, "{input}");
    assert!(input.contains("Pick a colour."), "{input}");
    assert!(!input.contains("Continue the original."), "{input}");
    assert_eq!(state.open_questions().count(), 0);
    assert_eq!(
        bodies(&w),
        [
            "First response.",
            "Still in the original.",
            "I will use green."
        ]
    );
    assert_eq!(
        said(&w).iter().map(|m| m.thread).collect::<Vec<_>>(),
        [None, None, Some(second)]
    );
    w.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_pick_leaves_the_command_running_and_saves_the_message_for_the_new_model() {
    use x100_core::harness::ModelName;
    use x100_core::message::ChatPick;
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let shell = format!(
        r#"{{ run = "until [ -e '{}' ]; do sleep 0.02; done" }}"#,
        go.display()
    );
    let first = held_script(&[on(
        "Build the waitlist",
        &[
            &say("Beginning."),
            &shell,
            LOOK,
            &say("Command finished."),
            WAIT,
        ],
    )]);
    let second = held_script(&[on("Check mobile", &[&say("Taking over."), REPORT])])
        .replace("fake-lead", "fake-second")
        .replace("fake-one", "fake-two")
        .replace("input = 1.0", "input = 9.0");
    let providers = [second.as_str()];
    let mut setup = Setup::new(&first);
    setup.providers = &providers;
    setup.serial = false;
    let w = World::new(setup).await;
    w.send("Build the waitlist").await;
    let original = wrote(&w, "Beginning.").await.lease.unwrap();
    assert_eq!(w.state().lease(original).unwrap().grant.model.0, "fake-one");
    w.orch
        .send_chat_with(
            w.project,
            "Check mobile".into(),
            vec![],
            None,
            Some(ChatPick {
                model: Some(ModelName("fake-two".into())),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        w.state().lease(original).unwrap().state,
        LeaseState::Running
    );
    std::fs::write(go, "").unwrap();
    assert_eq!(wrote(&w, "Command finished.").await.lease, Some(original));
    let next = wrote(&w, "Taking over.").await.lease.unwrap();
    assert_ne!(original, next);
    assert_eq!(w.state().lease(next).unwrap().grant.model.0, "fake-two");
    let delivered: Vec<_> =
        rows(&w, ThreadKind::Run)
            .into_iter()
            .filter_map(|r| match r.body {
                ItemBody::Input {
                    kind:
                        InputKind::Builder
                        | InputKind::Delivery
                        | InputKind::Steer
                        | InputKind::WaitResult,
                    text,
                    ..
                } if text.contains("Check mobile") => r.lease,
                _ => None,
            })
            .collect();
    assert_eq!(delivered, [next]);
    w.finish().await;
}
