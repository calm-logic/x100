//! Where the rating of the builder's first message stands in the fold: due once the builder
//! writes, rated by one `ChiefRated`, passed for a log from before ratings, and refused when no
//! message waits for it.

use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::{AgentId, HarnessId, MessageId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::rating::{ChiefRating, Rated};
use x100_core::testing::{LogBuilder, START};

const CEO: AgentId = AgentId::from_u128(1);

fn created() -> LogBuilder {
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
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
            model: None,
            effort: None,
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
    assert_eq!(b.state().rating_due(), Some(first));
    b.push(Actor::Daemon, rated(first));
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().chief_rating().unwrap().message, first);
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
