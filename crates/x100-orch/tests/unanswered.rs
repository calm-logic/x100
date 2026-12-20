mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{Answer, ChatItem, ProjectState};
use x100_core::harness::ModelName;
use x100_core::id::{AgentId, InboxItemId, MessageId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::run::{
    Lease, LeaseEvent, LeaseGrant, LeaseStart, RetireReason, Run, RunEvent, RunPurpose, View,
};
use x100_core::task::TaskState;

const SCRIPT: &str = r##"
[harness]
name = "fake-unanswered"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# A project lead that reads a request and writes nothing, however often it is reminded.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Add a search box" }
repeat = true
steps = [{ thinking = "Thinking about a search box." }, { call = { task = { search = { status = ["open"] } } } }]

# An update that asks nothing, which the project lead rightly leaves without a word.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The check passed" }
repeat = true
steps = [{ text = "Noted." }]

# A turn long enough for the builder to write again before it ends, that does nothing.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Add a footer" }
repeat = true
steps = [{ sleep_ms = 1500 }, { thinking = "Thinking about a footer." }, { call = { task = { search = { status = ["open"] } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Add a header" }
repeat = true
steps = [{ thinking = "Thinking about a header." }, { call = { task = { search = { status = ["open"] } } } }]

# A question answered in a line, at the end of a turn long enough for a second message to arrive
# during it.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "What colour is the button?" }
steps = [
  { sleep_ms = 1500 },
  { text = "Green." },
]

# Reminded about the banner, the project lead answers. Listed first: the reminder quotes the message,
# which the next entry also matches.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "- Add a banner" }
steps = [
  { text = "A banner is new work: I will open it when the form is done." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Add a banner" }
steps = [{ thinking = "Thinking about a banner." }, { call = { task = { search = { status = ["open"] } } } }]

# The project lead answers the builder's comment, and nothing else.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Is the waitlist live?" }
steps = [
  { call = { comment = { on = "{{input:On}}", text = "Yes.", in_reply_to = "{{input:Comment}}" } } },
]

# Work under way: the project lead hands it to Tech, Tech to a worker that takes its time.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build the waitlist" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Waitlist form", ask = "A form for the waitlist.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Waitlist form" }
steps = [
  { call = { delegate = { name = "UI", task = { new = { title = "Write the form", ask = "Name and email.", attachments = [] } }, effort = "low" } }, save = "form" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: UI\n", input_contains = "A task for you: Write the form" }
steps = [
  { sleep_ms = 1500 },
  { write = "index.html", content = "<form><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for an email.", no_evidence = "This test has no browser." } } },
]

# The builder adds to the work under way: the project lead comments on Tech's task and keeps waiting.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make the button green" }
steps = [
  { call = { comment = { on = "{{story.task}}", text = "The builder wants the button green." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "The form asks for an email." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "The builder wants the button green." }
steps = [{ text = "Noted." }]

# The project lead puts a card up for a colour, and when the builder answers it only waits.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pick a paint colour." }
steps = [
  { call = { ask = { text = "Teal or plum?", header = "Paint", options = [{ label = "Teal", description = "Cool" }, { label = "Plum", description = "Warm" }] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "- Teal" }
steps = [
  { text = "Teal it is: only the walls change." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Noted.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Teal" }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Teal chosen.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pick a trim colour." }
steps = [
  { call = { ask = { text = "Oak or ash?", header = "Trim", options = [{ label = "Oak", description = "Warm" }, { label = "Ash", description = "Pale" }] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Oak" }
steps = [
  { text = "Oak trim: the doors change, the windows keep their colour." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Oak chosen.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pick a door colour." }
steps = [
  { call = { ask = { text = "Red or blue?", header = "Doors", options = [{ label = "Red", description = "Bold" }, { label = "Blue", description = "Calm" }] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "- Paint the fence" }
steps = [
  { text = "The fence and the shed are both on the list." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Noted.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Paint the fence" }
steps = [
  { sleep_ms = 1500 },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Painting.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Finish the gate." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The gate is finished." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The deploy finished." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Deployed.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The waitlist form is in." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]
"##;

fn reminders(log: &[Envelope<ProjectEvent>]) -> Vec<(AgentId, Vec<MessageId>, u32)> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Unanswered { messages, turns },
                        ..
                    },
            } => Some((*agent, messages.clone(), *turns)),
            _ => None,
        })
        .collect()
}

fn notices(s: &ProjectState) -> Vec<String> {
    s.chat()
        .iter()
        .filter_map(|c| match c.item {
            ChatItem::Message(m) => s.message(m),
            _ => None,
        })
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect()
}

fn lead_turns(s: &ProjectState, project_lead: AgentId) -> u32 {
    s.agent(project_lead)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .map(|d| d.turns)
        .sum()
}

async fn world() -> World {
    World::new(Setup::new(SCRIPT)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_never_answers_is_reminded_up_to_the_limit_then_the_builder_is_told() {
    let w = world().await;
    let asked = w.say("Add a search box, please.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.lead, vec![asked], 1), (w.lead, vec![asked], 2)],
        "two reminders, as many as a task's nudges before its limit of three turns"
    );
    assert_eq!(
        notices(&s),
        [
            "The project lead ended its turns without answering \"Add a search box, please.\". Ask again, \
          or see the Log for what it did."
        ]
    );
    assert_eq!(lead_turns(&s, w.lead), 3);

    let length = w.log().len();
    w.settle().await;
    assert_eq!(w.log().len(), length);
    assert_eq!(s.tasks().count(), 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_needs_no_reply_is_never_unanswered() {
    let w = world().await;
    let told = w.say("The check passed on main.\nNo reply needed.").await;
    w.settle().await;
    let s = w.state();
    assert!(reminders(&w.log()).is_empty(), "no reminder");
    assert!(notices(&s).is_empty(), "and no notice");
    assert_eq!(lead_turns(&s, w.lead), 1, "the one turn that read it");
    assert_eq!(s.message(told).unwrap().answer, Answer::Handled);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reminded_lead_is_never_idle_while_its_reminder_waits() {
    let w = world().await;
    w.say("Add a search box, please.").await;
    w.settle().await;
    let log = w.log();
    let mut waiting = false;
    let mut reminded = 0;
    for e in &log {
        match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Unanswered { .. },
                        ..
                    },
            } if *agent == w.lead => {
                waiting = true;
                reminded += 1;
            }
            ProjectEvent::Lease {
                event: LeaseEvent::TurnStarted { .. },
                ..
            } => waiting = false,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::WentIdle,
            } if *agent == w.lead => {
                assert!(
                    !waiting,
                    "the project lead went idle at #{} with a reminder waiting",
                    e.seq.0
                )
            }
            _ => {}
        }
    }
    assert_eq!(reminded, 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_message_before_the_first_is_handled_does_not_double_the_reminders() {
    let w = world().await;
    let footer = w.say("Add a footer.").await;
    w.until("the project lead reads the first message", |s| {
        lead_turns(s, s.project().unwrap().lead) == 1
    })
    .await;
    let header = w.say("Add a header.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.lead, vec![footer], 1), (w.lead, vec![footer, header], 2)],
        "one reminder a turn, naming both once the second is read"
    );
    assert_eq!(
        notices(&s),
        [
            "The project lead ended its turns without answering \"Add a footer.\" and \"Add a header.\". \
          Ask again, or see the Log for what it did."
        ]
    );
    assert_eq!(lead_turns(&s, w.lead), 3);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_arrives_during_a_turn_is_judged_by_the_turn_that_reads_it() {
    let w = world().await;
    w.say("What colour is the button?").await;
    w.until("the project lead reads the question", |s| {
        lead_turns(s, s.project().unwrap().lead) == 1
    })
    .await;
    let banner = w.say("Add a banner.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.lead, vec![banner], 1)],
        "the turn that answered the question had not read the banner; the one that read it \
         left it, and was reminded once"
    );
    assert!(notices(&s).is_empty());
    let last = s.chat().last().unwrap();
    assert!(
        matches!(last.item, ChatItem::Message(m) if s.message(m).unwrap().message.body.starts_with("A banner is new work")),
        "the reminded project lead answered"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_joins_work_the_lead_holds_brings_no_reminder() {
    let w = world().await;
    w.send("Build the waitlist").await;
    w.until("the worker is at work", |s| {
        s.agents().any(|a| {
            a.name == "UI"
                && a.leases
                    .iter()
                    .any(|d| s.lease(*d).is_some_and(|d| d.turns > 0))
        })
    })
    .await;
    w.say("Make the button green too.").await;
    w.settle().await;
    let s = w.state();
    let log = w.log();
    assert!(
        log.iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Commented(c) if c.body == "The builder wants the button green."
        )),
        "the project lead passed it on in a turn of its own"
    );
    assert!(reminders(&log).is_empty());
    assert!(notices(&s).is_empty());
    assert!(s.tasks().all(|t| matches!(t.state, TaskState::Done(..))));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_no_turn_was_given_is_never_brought_up() {
    let w = world().await;
    let message = MessageId::from_u128(5);
    let item = InboxItemId::from_u128(7);
    let lease = Lease::first(RunId::from_u128(8));
    let on = |event| ProjectEvent::Lease { lease, event };
    w.store
        .log
        .append_all(vec![
            (
                Actor::Builder,
                ProjectEvent::MessageSent(Message::new(
                    message,
                    Route::BuilderToLead,
                    "Thanks, that is all.",
                )),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: w.lead,
                    event: AgentEvent::Delivered {
                        item,
                        what: InboxItem::Message { message },
                    },
                },
            ),
            (
                Actor::Daemon,
                ProjectEvent::RunOpened(Run {
                    continues: None,
                    id: lease.run,
                    agent: w.lead,
                    purpose: RunPurpose::Work,
                    task: None,
                    parent: None,
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Run {
                    run: lease.run,
                    event: RunEvent::LeaseGranted {
                        generation: lease.generation,
                        grant: LeaseGrant {
                            harness: harness_id(0),
                            model: ModelName("fake-one".into()),
                            effort: Effort::High,
                            machine: MACHINE,
                            view: View::Headless,
                            why: LeaseStart::Wake,
                            chosen: Default::default(),
                        },
                    },
                },
            ),
            (
                Actor::Daemon,
                on(LeaseEvent::TurnStarted { given: vec![item] }),
            ),
            (Actor::Daemon, on(LeaseEvent::TurnEnded)),
            (
                Actor::Daemon,
                on(LeaseEvent::Retired(RetireReason::WarmTooLong)),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: w.lead,
                    event: AgentEvent::WentIdle,
                },
            ),
        ])
        .unwrap();
    assert_eq!(
        w.state().message(message).unwrap().answer,
        Answer::Read,
        "the fold reads it as read and never handled"
    );
    let waitlist = TaskId::from_u128(61);
    w.store
        .log
        .append(
            Actor::Agent(w.lead),
            ProjectEvent::TaskOpened {
                task: x100_core::task::Task {
                    id: waitlist,
                    title: "Waitlist status".into(),
                    ask: "The waitlist must be live.".into(),
                    part: None,
                    conversation: None,
                    raised_by: Party::Agent(w.lead),
                    attachments: vec![],
                    parent: None,
                    specs: vec![],
                    codebases: vec![],
                },
                opening: x100_core::task::Opening::Raised,
            },
        )
        .unwrap();
    w.orch
        .comment(
            w.project,
            Target::Task(waitlist),
            "Is the waitlist live?".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    assert_eq!(
        lead_turns(&w.state(), w.lead),
        2,
        "the earlier build's turn, and the one that answered the comment"
    );
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&w.state()).is_empty());
    w.finish().await;
}

async fn answer_the_card(w: &World, label: &str) -> MessageId {
    let card = w
        .state()
        .open_questions()
        .next()
        .expect("the project lead put a card up")
        .message
        .id;
    w.orch
        .send_chat(w.project, label.into(), vec![], Some(card))
        .await
        .expect("the card is answered")
        .message
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_only_waits_after_a_card_answer_is_reminded_and_then_answers() {
    let w = world().await;
    w.send("Pick a paint colour.").await;
    w.until("the card is up", |s| s.open_questions().count() == 1)
        .await;
    let teal = answer_the_card(&w, "Teal").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(reminders(&w.log()), [(w.lead, vec![teal], 1)]);
    assert!(notices(&s).is_empty());
    assert_eq!(s.message(teal).unwrap().answer, Answer::Handled);
    let last = s.chat().last().unwrap();
    assert!(
        matches!(last.item, ChatItem::Message(m) if s.message(m).unwrap().message.body == "Teal it is: only the walls change."),
        "the reminded project lead answered in the chat"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_replies_to_a_card_answer_and_waits_is_not_reminded() {
    let w = world().await;
    w.send("Pick a trim colour.").await;
    w.until("the card is up", |s| s.open_questions().count() == 1)
        .await;
    let oak = answer_the_card(&w, "Oak").await;
    w.settle().await;
    let s = w.state();
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&s).is_empty());
    assert_eq!(s.message(oak).unwrap().answer, Answer::Handled);
    assert_eq!(lead_turns(&s, w.lead), 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_answers_the_message_that_brought_it() {
    let w = world().await;
    let asked = w.send("Pick a door colour.").await;
    w.until("the card is up", |s| s.open_questions().count() == 1)
        .await;
    w.settle().await;
    let s = w.state();
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&s).is_empty());
    assert!(s.task(asked).is_some());
    let message = s
        .messages()
        .find(|m| {
            m.message.body == "Pick a door colour." && m.message.route == Route::BuilderToLead
        })
        .unwrap();
    assert_eq!(message.answer, Answer::Handled);
    assert_eq!(lead_turns(&s, w.lead), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_reply_covers_two_messages_in_a_row() {
    let w = world().await;
    w.send("Paint the fence.").await;
    w.until("the project lead reads the first message", |s| {
        lead_turns(s, s.project().unwrap().lead) == 1
    })
    .await;
    let shed = w.say("Paint the shed too.").await;
    w.settle().await;
    let s = w.state();
    let fence = s
        .messages()
        .find(|m| m.message.body == "Paint the fence." && m.message.route == Route::BuilderToLead)
        .unwrap()
        .message
        .id;
    assert_eq!(reminders(&w.log()), [(w.lead, vec![fence], 1)]);
    assert!(notices(&s).is_empty());
    assert_eq!(s.message(fence).unwrap().answer, Answer::Handled);
    assert_eq!(s.message(shed).unwrap().answer, Answer::Handled);
    assert_eq!(lead_turns(&s, w.lead), 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_turn_that_ends_in_a_report_is_never_reminded() {
    let w = world().await;
    let gate = w.send("Finish the gate.").await;
    w.settle().await;
    let s = w.state();
    assert!(matches!(s.task(gate).unwrap().state, TaskState::Done(..)));
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&s).is_empty());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_waits_with_nothing_to_answer_is_never_reminded() {
    let w = world().await;
    w.send("The deploy finished.\nNo reply needed.").await;
    w.settle().await;
    let s = w.state();
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&s).is_empty());
    assert_eq!(lead_turns(&s, w.lead), 1);
    w.finish().await;
}
