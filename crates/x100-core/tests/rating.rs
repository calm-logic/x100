//! Where the ratings of the builder's requests stand in the fold: the first message due once the
//! builder writes, rated by one `ChiefRated`, passed for a log from before ratings, and refused
//! when no message waits for it; each new task of the builder's after the first due in turn,
//! while the chat's picker is on Automatic.

use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::{AgentId, HarnessId, MessageId, TaskId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::rating::{ChiefRating, Rated, Rates};
use x100_core::testing::{LogBuilder, START};

const CEO: AgentId = AgentId::from_u128(1);

fn created() -> LogBuilder {
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo: CEO,
            charter: "c".into(),
            effort: EffortRange::new(Effort::Low, Effort::Medium).unwrap(),
            settings: Settings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                after_merge: None,
                reflection: Default::default(),
                allowed: Default::default(),
            },
        },
    );
    b
}

fn message(b: &mut LogBuilder, n: u128) -> MessageId {
    let id = MessageId::from_u128(n);
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id,
            route: Route::BuilderToCeo,
            body: "hello".into(),
            attachments: Vec::new(),
            in_reply_to: None,
            question: None,
        }),
    );
    id
}

fn rated(message: MessageId) -> ProjectEvent {
    ProjectEvent::ChiefRated(ChiefRating::new(message, Rated::NotConnected))
}

/// The cause the fold gives for `event` after `b`'s log.
fn refused(b: LogBuilder, event: ProjectEvent) -> Corrupt {
    let mut log = b.finish();
    let last = log.last().unwrap();
    let mut next = last.clone();
    next.seq = x100_core::event::Seq(last.seq.0 + 1);
    next.event = event;
    log.push(next);
    ProjectState::fold(&log).unwrap_err().cause
}

#[test]
fn the_first_message_waits_for_its_rating_and_later_ones_do_not() {
    let mut b = created();
    assert_eq!(b.state().rating_due(), None);
    let first = message(&mut b, 1);
    message(&mut b, 2);
    assert_eq!(b.state().rating_due(), Some(Rates::Message(first)));
    b.push(Actor::Daemon, rated(first));
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().chief_rating().unwrap().of, Rates::Message(first));
    // Only one rating, and only of the message that waits.
    assert!(matches!(refused(b, rated(first)), Corrupt::RatingNotDue));
}

#[test]
fn a_chief_that_answered_with_no_rating_is_never_rated() {
    let mut b = created();
    let first = message(&mut b, 1);
    let of = HarnessModel {
        harness: HarnessId::from_u128(1),
        model: ModelName("m".into()),
    };
    b.start_driver(CEO, of, Effort::Low, x100_core::driver::StartReason::Wake);
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().chief_rating(), None);
    assert!(matches!(refused(b, rated(first)), Corrupt::RatingNotDue));
}

#[test]
fn a_range_set_for_the_chief_is_remembered() {
    let mut b = created();
    assert!(!b.state().chief_range_set());
    b.push(
        Actor::Builder,
        ProjectEvent::Agent {
            agent: CEO,
            event: x100_core::agent::AgentEvent::EffortSet(EffortRange::FULL),
        },
    );
    assert!(b.state().chief_range_set());
}

/// The builder's task `n`, opened for the chief at the top of the tree.
fn builder_task(b: &mut LogBuilder, n: u128) -> TaskId {
    let id = TaskId::from_u128(n);
    b.push(
        Actor::Agent(CEO),
        ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id,
                title: format!("task {n}"),
                ask: "Do it.".into(),
                part: None,
                raised_by: x100_core::party::Party::Builder,
                attachments: Vec::new(),
                parent: None,
                serves: None,
                also_serves: Vec::new(),
                spec_ids: Vec::new(),
                codebases: Vec::new(),
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                delegator: x100_core::party::Party::Builder,
                assignee: CEO,
                effort: Effort::Low,
                models: vec![],
                parent_tier: None,
                handed_from: None,
                fresh: false,
            }),
        },
    );
    id
}

fn effort_set(by: Actor, range: EffortRange) -> (Actor, ProjectEvent) {
    (
        by,
        ProjectEvent::Agent {
            agent: CEO,
            event: x100_core::agent::AgentEvent::EffortSet(range),
        },
    )
}

/// The owner's decision of 2026-11-28: each new task of the builder's is rated, not only the
/// first message, and only while the picker is on Automatic.
#[test]
fn each_new_builder_task_after_the_first_waits_for_its_rating_while_the_picker_is_automatic() {
    let mut b = created();
    let first = message(&mut b, 1);
    b.push(Actor::Daemon, rated(first));
    // The rating's own range is the daemon's, not a choice a later rating must keep.
    let (by, set) = effort_set(
        Actor::Daemon,
        EffortRange::new(Effort::Low, Effort::Low).unwrap(),
    );
    b.push(by, set);
    assert!(!b.state().chief_range_set());
    // The first task is the first message's request, rated with it.
    builder_task(&mut b, 10);
    assert_eq!(b.state().rating_due(), None);
    let second = builder_task(&mut b, 11);
    assert_eq!(b.state().rating_due(), Some(Rates::Task(second)));
    // A pick in the chat decides instead, for as long as it holds.
    let pick = ProjectEvent::ChatPickSet;
    b.push(
        Actor::Builder,
        pick(Some(x100_core::message::ChatPick {
            model: None,
            effort: Some(Effort::High),
            fix_subagents: false,
        })),
    );
    assert_eq!(b.state().rating_due(), None);
    b.push(Actor::Builder, pick(None));
    assert_eq!(b.state().rating_due(), Some(Rates::Task(second)));
    b.push(
        Actor::Daemon,
        ProjectEvent::ChiefRated(ChiefRating::new(second, Rated::NotConnected)),
    );
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().chief_rating().unwrap().of, Rates::Task(second));
    assert!(matches!(
        refused(
            b,
            ProjectEvent::ChiefRated(ChiefRating::new(second, Rated::NotConnected))
        ),
        Corrupt::RatingNotDue
    ));
}

/// A reflection is the chief's own, and asks nothing of the product, so it is never rated.
#[test]
fn a_reflection_is_not_rated() {
    let mut b = created();
    let first = message(&mut b, 1);
    b.push(Actor::Daemon, rated(first));
    builder_task(&mut b, 10);
    let reflection = builder_task(&mut b, 11);
    b.push(
        Actor::Builder,
        ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
            task: reflection,
            trigger: x100_core::signal::Trigger::Builder,
        }),
    );
    assert_eq!(b.state().rating_due(), None);
}
