use std::sync::Arc;
use std::time::Duration;

use x100_core::agent::AgentEvent;
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::harness::OneOffPurpose;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::rating::{LeadRating, Rated, Rates};
use x100_gate::rate;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::oneoff::{Called, OneOff, call};
use crate::store::blocking;

pub(crate) const RATE_WITHIN: Duration = Duration::from_secs(5);

pub(crate) async fn before_turn(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
) -> bool {
    let due = {
        let ctx = Arc::clone(ctx);
        blocking(move || {
            ctx.store.log.with_state(|s| {
                let lead = s.project()?.lead;
                let of = s.rating_due().filter(|_| agent == lead)?;
                let request = match of {
                    Rates::Message(m) => s.message(m)?.message.body.clone(),
                    Rates::Task(t) => {
                        let t = &s.task(t)?.task;
                        format!("{}\n\n{}", t.title, t.ask)
                    }
                };
                Some((lead, of, request))
            })
        })
        .await
    };
    let Some((lead, of, body)) = due else {
        return false;
    };
    let purpose = match of {
        Rates::Message(message) => OneOffPurpose::Rate { message },
        Rates::Task(task) => OneOffPurpose::RateTask { task },
    };
    let one = OneOff {
        agent: lead,
        lease: None,
        purpose,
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
    let rating = LeadRating::new(of, rated);
    let ctx = Arc::clone(ctx);
    let recorded = blocking(move || {
        ctx.commit(|s, _| {
            if s.rating_due() != Some(of) {
                return (events, ());
            }
            let range = rating
                .effort
                .filter(|_| !s.lead_range_set())
                .map(|e| EffortRange::new(e, e).expect("one effort is a range"));
            events.push((Actor::Daemon, ProjectEvent::LeadRated(rating)));
            if let Some(range) = range {
                events.push((
                    Actor::Daemon,
                    ProjectEvent::Agent {
                        agent: lead,
                        event: AgentEvent::EffortSet(range),
                    },
                ));
            }
            (events, ())
        })
    })
    .await;
    if let Err(e) = recorded {
        eprintln!("x100: the rating of the builder's request could not be recorded: {e}");
    }
    true
}
