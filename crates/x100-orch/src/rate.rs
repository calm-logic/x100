//! The rating of the builder's first message, made before the chief's turn on it, so the chief's
//! first driver already runs at the tier and effort it gives.
//!
//! The rating is a one-off call ([`crate::oneoff::call`]) charged to the project. It is asked
//! once, with no second try, and waits at most [`RATE_WITHIN`]: no decision model, an error, a
//! refusal or no answer in time each give the chief the mid tier and leave its effort range as it
//! stands. What came of it is one `ChiefRated` event, in the same append as the call's own events
//! and, for a rating, the chief's range set to the rated effort alone unless its range was set
//! since the project was created.

use std::sync::Arc;
use std::time::Duration;

use x100_core::agent::AgentEvent;
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::harness::OneOffPurpose;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::rating::{ChiefRating, Rated};
use x100_gate::rate;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::oneoff::{Called, OneOff, call};
use crate::store::blocking;

/// The longest the chief's first turn waits on the decision model. Vendors claim a fraction of a
/// second; a model this slow is passed over rather than waited for.
pub(crate) const RATE_WITHIN: Duration = Duration::from_secs(5);

/// Rates the builder's first message if `agent` is the chief and the message waits for its
/// rating. Records what came of it, whatever that was, so the turn that follows is decided on it.
/// `true` if it asked, which may have taken up to [`RATE_WITHIN`].
pub(crate) async fn before_turn(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
) -> bool {
    let due = {
        let ctx = Arc::clone(ctx);
        blocking(move || {
            ctx.store.log.with_state(|s| {
                let ceo = s.project()?.ceo;
                let message = s.rating_due().filter(|_| agent == ceo)?;
                Some((ceo, message, s.message(message)?.message.body.clone()))
            })
        })
        .await
    };
    let Some((ceo, message, body)) = due else {
        return false;
    };
    let one = OneOff {
        agent: ceo,
        driver: None,
        purpose: OneOffPurpose::Rate { message },
        asking: rate::asking(&body),
        within: RATE_WITHIN,
        again_after: &[],
    };
    let (called, mut events) = call(shared, ctx, one).await;
    let rated = match called {
        Called::NotConnected => Rated::NotConnected,
        Called::NoAnswer { call, why } => Rated::NoAnswer { call, why },
        Called::Answered { call, picks } => {
            let (difficulty, confidence) = rate::difficulty(&picks);
            Rated::Answered {
                call,
                difficulty,
                confidence,
            }
        }
    };
    let rating = ChiefRating::new(message, rated);
    let ctx = Arc::clone(ctx);
    let recorded = blocking(move || {
        ctx.commit(|s, _| {
            // Only the chief's turns rate, and they run one at a time, so the message still waits.
            if s.rating_due() != Some(message) {
                return (Vec::new(), ());
            }
            let range = rating
                .effort
                .filter(|_| !s.chief_range_set())
                .map(|e| EffortRange::new(e, e).expect("one effort is a range"));
            events.push((Actor::Daemon, ProjectEvent::ChiefRated(rating)));
            if let Some(range) = range {
                events.push((
                    Actor::Daemon,
                    ProjectEvent::Agent {
                        agent: ceo,
                        event: AgentEvent::EffortSet(range),
                    },
                ));
            }
            (events, ())
        })
    })
    .await;
    if let Err(e) = recorded {
        eprintln!("x100: the rating of the builder's first message could not be recorded: {e}");
    }
    true
}
