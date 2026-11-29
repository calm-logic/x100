//! A builder's message the chief leaves neither answered nor taken up as work, on the fake
//! harness. The chief is woken again with a reminder, up to the daemon's limit of turns without
//! progress; then the chat tells the builder, and nothing more happens. A message answered in a
//! line, one that joins work the chief holds, and one that arrives during a turn bring no false
//! alarm, and a second message does not double the reminders.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::Target;
use x100_core::driver::{Driver, DriverEvent, Purpose, RetireReason, StartReason, View};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{Answer, ChatItem, ProjectState};
use x100_core::harness::ModelName;
use x100_core::id::{AgentId, DriverId, InboxItemId, MessageId};
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundEnd, RoundEvent, RoundNo, RoundState};
use x100_core::party::Actor;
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

# A chief that reads a request and does nothing about it, however often it is reminded.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a search box" }
repeat = true
steps = [{ text = "Thinking about a search box." }]

# An update that asks nothing, which the chief rightly leaves without a word.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The check passed" }
repeat = true
steps = [{ text = "Noted." }]

# A turn long enough for the builder to write again before it ends, that does nothing.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a footer" }
repeat = true
steps = [{ sleep_ms = 1500 }, { text = "Thinking about a footer." }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a header" }
repeat = true
steps = [{ text = "Thinking about a header." }]

# A question answered in a line, at the end of a turn long enough for a second message to arrive
# during it.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "What colour is the button?" }
steps = [
  { sleep_ms = 1500 },
  { call = { message = { to = "builder", body = "Green.", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

# Reminded about the banner, the chief answers. Listed first: the reminder quotes the message,
# which the next entry also matches.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "- Add a banner" }
steps = [
  { call = { message = { to = "builder", body = "A banner is new work: I will open it when the form is done.", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a banner" }
steps = [{ text = "Thinking about a banner." }]

# The chief answers the builder's comment, and nothing else.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Is the waitlist live?" }
steps = [
  { call = { comment = { on = "{{input:On}}", body = "Yes.", in_reply_to = "{{input:Comment}}" } } },
]

# Work under way: the chief hands it to Tech, Tech to a worker that takes its time.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build the waitlist" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Waitlist form", ask = "A form for the waitlist.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { on = { report = "{{story.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Waitlist form" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes pages." } }, task = { new = { level = "task", produces = ["code"], title = "Write the form", ask = "Name and email.", attachments = [] } }, effort = "low" } }, save = "form" },
  { call = { wait = { on = { report = "{{form.task}}" }, task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: UI\n", input_contains = "A task for you: Write the form" }
steps = [
  { sleep_ms = 1500 },
  { write = "index.html", content = "<form><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for an email.", no_evidence = "This test has no browser." } } },
]

# The builder adds to the work under way: the chief comments on Tech's task and keeps waiting.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Make the button green" }
steps = [
  { call = { comment = { on = "{{story.task}}", body = "The builder wants the button green." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The form asks for an email." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The builder wants the button green." }
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The waitlist form is in." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]
"##;

/// The reminders delivered, in order: who, which messages, how many turns.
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

/// The daemon's notices in the chat.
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

fn chief_turns(s: &ProjectState, chief: AgentId) -> u32 {
    s.agent(chief)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d))
        .map(|d| d.turns)
        .sum()
}

async fn world() -> World {
    World::new(Setup::new(SCRIPT)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_that_never_answers_is_reminded_up_to_the_limit_then_the_builder_is_told() {
    let w = world().await;
    let asked = w.say("Add a search box, please.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.ceo, vec![asked], 1), (w.ceo, vec![asked], 2)],
        "two reminders, as many as a task's nudges before its limit of three turns"
    );
    assert_eq!(
        notices(&s),
        [
            "The chief ended its turns without answering \"Add a search box, please.\". Ask again, \
          or see the Log for what it did."
        ]
    );
    assert_eq!(chief_turns(&s, w.ceo), 3);

    // Nothing more: no further turn, reminder or notice.
    let length = w.log().len();
    w.settle().await;
    assert_eq!(w.log().len(), length);
    assert_eq!(s.tasks().count(), 0);
    w.finish().await;
}

/// The owner's decision of 2026-11-28: a message that says it needs no reply never counts as
/// unanswered, so the chief's silence costs no reminder and tells the builder nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_needs_no_reply_is_never_unanswered() {
    let w = world().await;
    let told = w.say("The check passed on main.\nNo reply needed.").await;
    w.settle().await;
    let s = w.state();
    assert!(reminders(&w.log()).is_empty(), "no reminder");
    assert!(notices(&s).is_empty(), "and no notice");
    assert_eq!(chief_turns(&s, w.ceo), 1, "the one turn that read it");
    assert_eq!(s.message(told).unwrap().answer, Answer::Handled);
    w.finish().await;
}

/// A reminder delivered as a turn ends keeps the chief at work: the Team tab never shows it idle
/// with a reminder waiting for it, from the reminder's delivery to the turn it is given to.
#[tokio::test(flavor = "multi_thread")]
async fn a_reminded_chief_is_never_idle_while_its_reminder_waits() {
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
            } if *agent == w.ceo => {
                waiting = true;
                reminded += 1;
            }
            ProjectEvent::Driver {
                event: DriverEvent::TurnStarted { .. },
                ..
            } => waiting = false,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::WentIdle,
            } if *agent == w.ceo => {
                assert!(
                    !waiting,
                    "the chief went idle at #{} with a reminder waiting",
                    e.seq.0
                )
            }
            _ => {}
        }
    }
    assert_eq!(reminded, 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_message_before_the_first_is_handled_does_not_double_the_reminders() {
    let w = world().await;
    let footer = w.say("Add a footer.").await;
    w.until("the chief reads the first message", |s| {
        chief_turns(s, s.project().unwrap().ceo) == 1
    })
    .await;
    let header = w.say("Add a header.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.ceo, vec![footer], 1), (w.ceo, vec![footer, header], 2)],
        "one reminder a turn, naming both once the second is read"
    );
    assert_eq!(
        notices(&s),
        [
            "The chief ended its turns without answering \"Add a footer.\" and \"Add a header.\". \
          Ask again, or see the Log for what it did."
        ]
    );
    assert_eq!(chief_turns(&s, w.ceo), 3);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_arrives_during_a_turn_is_judged_by_the_turn_that_reads_it() {
    let w = world().await;
    w.say("What colour is the button?").await;
    w.until("the chief reads the question", |s| {
        chief_turns(s, s.project().unwrap().ceo) == 1
    })
    .await;
    // Arrives before the chief's answer to the question, which does not answer it.
    let banner = w.say("Add a banner.").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        reminders(&w.log()),
        [(w.ceo, vec![banner], 1)],
        "the turn that answered the question had not read the banner; the one that read it \
         left it, and was reminded once"
    );
    assert!(notices(&s).is_empty());
    let last = s.chat().last().unwrap();
    assert!(
        matches!(last.item, ChatItem::Message(m) if s.message(m).unwrap().message.body.starts_with("A banner is new work")),
        "the reminded chief answered"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_joins_work_the_chief_holds_brings_no_reminder() {
    let w = world().await;
    w.send("Build the waitlist").await;
    w.until("the worker is at work", |s| {
        s.agents().any(|a| {
            a.role == "UI"
                && a.drivers
                    .iter()
                    .any(|d| s.driver(*d).is_some_and(|d| d.turns > 0))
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
        "the chief passed it on in a turn of its own"
    );
    assert!(reminders(&log).is_empty());
    assert!(notices(&s).is_empty());
    assert!(s.tasks().all(|t| matches!(t.state, TaskState::Done(..))));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_no_turn_was_given_is_never_brought_up() {
    let w = world().await;
    // As a log an earlier build wrote holds it: a message of the builder's that a turn of the
    // chief's was given and ended without answering, before the rule existed.
    let message = MessageId::from_u128(5);
    let item = InboxItemId::from_u128(7);
    let driver = DriverId::from_u128(8);
    let on = |event| ProjectEvent::Driver { driver, event };
    w.store
        .log
        .append_all(vec![
            (
                Actor::Builder,
                ProjectEvent::MessageSent(Message {
                    id: message,
                    route: Route::BuilderToCeo,
                    body: "Thanks, that is all.".into(),
                    attachments: vec![],
                    in_reply_to: None,
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: w.ceo,
                    event: AgentEvent::Delivered {
                        item,
                        what: InboxItem::Message { message },
                    },
                },
            ),
            (
                Actor::Daemon,
                ProjectEvent::DriverStarted(Driver {
                    id: driver,
                    agent: w.ceo,
                    harness: harness_id(0),
                    model: ModelName("fake-one".into()),
                    effort: Effort::High,
                    machine: MACHINE,
                    purpose: Purpose::Work,
                    view: View::Headless,
                    why: StartReason::Wake,
                    chosen: Default::default(),
                    task: None,
                }),
            ),
            (
                Actor::Daemon,
                on(DriverEvent::TurnStarted { given: vec![item] }),
            ),
            (Actor::Daemon, on(DriverEvent::TurnEnded)),
            (
                Actor::Daemon,
                on(DriverEvent::Retired(RetireReason::WarmTooLong)),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: w.ceo,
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
    let doc = x100_core::id::SpecDocId::from_u128(60);
    let spec = x100_core::id::SpecId::from_u128(61);
    w.store
        .log
        .append_all(vec![
            (
                Actor::Agent(w.ceo),
                ProjectEvent::SpecDocumentWritten(x100_core::spec::SpecDocument {
                    id: doc,
                    title: "Waitlist".into(),
                    description: "Waitlist spec".into(),
                    author: w.ceo,
                    revision: 1,
                    status: x100_core::spec::SpecStatus::Draft,
                }),
            ),
            (
                Actor::Agent(w.ceo),
                ProjectEvent::SpecificationWritten(x100_core::spec::Specification {
                    id: spec,
                    doc,
                    code: None,
                    title: "Waitlist status".into(),
                    body: "Waitlist must be live.".into(),
                    category: "Product".into(),
                    subcategory: None,
                    order: 0,
                    author: w.ceo,
                    revision: 1,
                    status: x100_core::spec::SpecStatus::Draft,
                }),
            ),
        ])
        .unwrap();
    w.orch
        .comment(
            w.project,
            Target::Spec(spec),
            "Is the waitlist live?".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    assert_eq!(
        chief_turns(&w.state(), w.ceo),
        2,
        "the earlier build's turn, and the one that answered the comment"
    );
    assert!(reminders(&w.log()).is_empty());
    assert!(notices(&w.state()).is_empty());
    w.finish().await;
}

/// A round of the objective that ends at its budget during the very turn in which the chief reads
/// the builder's message and leaves it: the chief holds no task then, since it reported the
/// round's task failed, which ends no round.
const ROUNDS: &str = r##"
[harness]
name = "fake-rounds"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# Reminded once round 1 is scored, the chief answers and stops round 2 the same way. Listed
# first: the reminder quotes the message, which the entry after the next also matches.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "has had no answer" }
steps = [
  { call = { message = { to = "builder", body = "Noted: a chart comes after the climb.", attachments = [] } } },
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "Not now." } }, summary = "Stopping." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Round 1 of the objective" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "Not now." } }, summary = "Waiting." } } },
]

# Spends past the round's budget, and says nothing to the builder.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a chart too" }
steps = [
  { usage = { input = 300000, output = 0 } },
  { text = "Thinking about a chart." },
]
"##;

#[tokio::test(flavor = "multi_thread")]
async fn a_reminder_at_a_rounds_end_waits_for_the_score_and_comes_with_the_next_round() {
    let w = World::new(Setup::new(ROUNDS)).await;
    w.orch
        .set_objective(
            w.project,
            Some(Objective {
                // Long enough that the chief's turn ends while the round is scored.
                command: "sleep 2; echo 1".into(),
                dir: PathBuf::new(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(30),
                round_budget: Money::from_micros(250_000),
                round_time: None,
                network: false,
            }),
        )
        .await
        .expect("the objective is set");
    w.until("round 1's task is reported and the chief rests", |s| {
        s.round(RoundNo(1))
            .is_some_and(|r| r.state == RoundState::Open)
            && s.tasks().count() == 1
            && s.tasks()
                .all(|t| !matches!(t.state, TaskState::InProgress(_)))
            && quiet(s)
    })
    .await;
    let asked = w.say("Add a chart too.").await;
    w.until("round 2 opens and the chief stops", |s| {
        s.round(RoundNo(2)).is_some() && quiet(s)
    })
    .await;

    let log = w.log();
    let reminder = log
        .iter()
        .enumerate()
        .find_map(|(i, e)| match &e.event {
            ProjectEvent::Agent {
                event:
                    AgentEvent::Delivered {
                        item,
                        what: InboxItem::Unanswered { messages, turns: 1 },
                    },
                ..
            } if *messages == [asked] => Some((i, *item)),
            _ => None,
        })
        .expect("the chief that reported the round without answering was reminded");
    let at = |p: &dyn Fn(&ProjectEvent) -> bool| log.iter().position(|e| p(&e.event)).unwrap();
    let ended = at(&|e| {
        matches!(
            e,
            ProjectEvent::Round {
                round: RoundNo(1),
                event: RoundEvent::Ended(RoundEnd::Budget)
            }
        )
    });
    let scored = at(&|e| {
        matches!(
            e,
            ProjectEvent::Round {
                round: RoundNo(1),
                event: RoundEvent::Scored(_)
            }
        )
    });
    assert!(
        ended < reminder.0 && reminder.0 < scored,
        "the reminder comes as the round ends, before it is scored"
    );
    let chief_turns: Vec<(usize, Vec<InboxItemId>)> = log
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match &e.event {
            ProjectEvent::Driver {
                driver,
                event: DriverEvent::TurnStarted { given },
            } if w
                .state()
                .driver(*driver)
                .is_some_and(|d| d.driver.agent == w.ceo) =>
            {
                Some((i, given.clone()))
            }
            _ => None,
        })
        .collect();
    assert!(
        chief_turns.iter().all(|(i, _)| *i < ended || *i > scored),
        "no turn of the chief's starts while the round is scored"
    );
    let (_, given) = chief_turns
        .iter()
        .find(|(i, _)| *i > scored)
        .expect("the chief has a turn once the round is scored");
    assert!(
        given.contains(&reminder.1),
        "the reminder waited and came with the score and round 2's task"
    );
    assert_eq!(reminders(&log).len(), 1, "and the answer ends it");
    assert!(notices(&w.state()).is_empty());
    w.finish().await;
}
