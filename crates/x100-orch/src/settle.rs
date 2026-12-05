//! Waits ending, and the inbox items that wake an agent.
//!
//! `Wait::ended_by` in core says which events end a wait: anything delivered to the waiter, or its
//! deadline. This applies it: each event a writer appends is checked against every open wait, and
//! a wait it ends is closed and its deadline job cancelled, in the same append. Nothing else closes
//! a wait, so the rule has one home.

use std::collections::BTreeSet;

use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, JobState};
use x100_core::party::Actor;
use x100_core::time::Clock;
use x100_core::wait::{Wait, WaitEnd};

use crate::ctx::Events;
use crate::ids::new_id;

/// The event that puts `what` in `agent`'s inbox. Anything new wakes a waiting or idle agent, and
/// ends its wait.
pub(crate) fn deliver(clock: &dyn Clock, agent: AgentId, what: InboxItem) -> (Actor, ProjectEvent) {
    let item = new_id(clock, InboxItemId::new);
    (
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::Delivered { item, what },
        },
    )
}

/// The waits `batch` ends, as the events that close them. `state` is the state before the batch.
/// What closing a wait delivers is looked at too, so an agent that held more than one wait, as an
/// earlier build let it, has them all ended by the first thing that reaches it.
pub(crate) fn settle(state: &ProjectState, batch: &Events, clock: &dyn Clock) -> Events {
    // A wait the batch ends itself, as a job's firing ends its deadline's, is not ended again by
    // the word of it that the batch delivers.
    let mut ended: BTreeSet<_> = batch
        .iter()
        .filter_map(|(_, e)| match e {
            ProjectEvent::Agent {
                event: AgentEvent::WaitEnded { wait, .. },
                ..
            } => Some(*wait),
            _ => None,
        })
        .collect();
    let mut out: Events = Vec::new();
    let mut seen = 0;
    let events = |out: &Events, i: usize| -> Option<ProjectEvent> {
        batch
            .get(i)
            .or_else(|| out.get(i - batch.len()))
            .map(|(_, e)| e.clone())
    };
    while let Some(event) = events(&out, seen) {
        seen += 1;
        for (agent, wait) in open_waits(state) {
            if ended.contains(&wait.id) {
                continue;
            }
            if let Some(end) = wait.ended_by(agent, &event) {
                ended.insert(wait.id);
                let deadline_fired = matches!(
                    event,
                    ProjectEvent::Job { job, event: JobEvent::Fired { .. } } if job == wait.deadline_job
                );
                close(state, agent, wait, end, !deadline_fired, clock, &mut out);
            }
        }
    }
    out
}

/// Closes the waits whose deadline has passed, or whose agent has been woken already, as a log an
/// earlier build wrote can leave them. Run when a project is attached, before its agents start
/// working.
pub(crate) fn reconcile(state: &ProjectState, clock: &dyn Clock) -> Events {
    let mut out = Vec::new();
    for (agent, wait) in open_waits(state) {
        let expired = matches!(
            state.job(wait.deadline_job).map(|j| j.state),
            None | Some(JobState::Done | JobState::Cancelled)
        );
        let woken = state.agent(agent).is_some_and(|a| {
            a.state != AgentState::Waiting(Waiting::OnWaits)
                || a.inbox.waiting().any(|id| a.inbox.wakes(id))
        });
        let end = if expired {
            WaitEnd::Expired
        } else if woken {
            WaitEnd::Arrived
        } else {
            continue;
        };
        close(state, agent, wait, end, true, clock, &mut out);
    }
    out
}

fn open_waits(state: &ProjectState) -> impl Iterator<Item = (AgentId, &Wait)> {
    state
        .agents()
        .flat_map(|a| a.waits.values().map(move |w| (a.id, w)))
}

/// Ends `wait`. A wait that something arrived for needs no word of its own, since what arrived is
/// in the inbox; one whose deadline came is told, so the agent has a turn to carry on in.
fn close(
    state: &ProjectState,
    agent: AgentId,
    wait: &Wait,
    end: WaitEnd,
    cancel_deadline: bool,
    clock: &dyn Clock,
    out: &mut Events,
) {
    out.push((
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WaitEnded { wait: wait.id, end },
        },
    ));
    let scheduled = matches!(
        state.job(wait.deadline_job).map(|j| j.state),
        Some(JobState::Scheduled { .. })
    );
    if cancel_deadline && scheduled {
        out.push((
            Actor::Daemon,
            ProjectEvent::Job {
                job: wait.deadline_job,
                event: JobEvent::Cancelled { by: Actor::Daemon },
            },
        ));
    }
    if end == WaitEnd::Expired {
        out.push(deliver(
            clock,
            agent,
            InboxItem::WaitEnded { wait: wait.id, end },
        ));
    }
}

#[cfg(test)]
mod tests {
    use x100_core::fold::ProjectState;
    use x100_core::job::JobEvent;
    use x100_core::testing::fernleaf;
    use x100_core::time::{FakeClock, Timestamp};

    use super::*;

    /// Fernleaf ends with the CEO waiting on its inbox, after its question to the builder.
    fn waiting_chief() -> (ProjectState, AgentId, Wait) {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).unwrap();
        let wait = state
            .agent(f.ceo)
            .unwrap()
            .waits
            .values()
            .next()
            .expect("the chief waits")
            .clone();
        (state, f.ceo, wait)
    }

    fn kinds(events: &Events) -> Vec<String> {
        events
            .iter()
            .map(|(_, e)| match e {
                ProjectEvent::Agent { event, .. } => format!("Agent.{}", event.name()),
                ProjectEvent::Job { event, .. } => format!("Job.{}", event.name()),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn anything_delivered_ends_the_wait_and_cancels_its_deadline() {
        let (state, ceo, _) = waiting_chief();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let message = InboxItem::Message {
            message: x100_core::id::MessageId::from_u128(900),
        };
        let ended = settle(&state, &vec![deliver(&clock, ceo, message)], &clock);
        // What arrived is in the inbox itself, so no item says the wait ended.
        assert_eq!(kinds(&ended), ["Agent.WaitEnded", "Job.Cancelled"]);
        assert!(matches!(
            &ended[0].1,
            ProjectEvent::Agent {
                event: AgentEvent::WaitEnded {
                    end: WaitEnd::Arrived,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn a_deadline_that_fires_ends_its_wait_and_says_so() {
        let (state, ceo, wait) = waiting_chief();
        let fired = ProjectEvent::Job {
            job: wait.deadline_job,
            event: JobEvent::Fired { at: wait.deadline },
        };
        let clock = FakeClock::new(wait.deadline);
        let ended = settle(&state, &vec![(Actor::Daemon, fired)], &clock);
        assert_eq!(kinds(&ended), ["Agent.WaitEnded", "Agent.Delivered"]);
        assert!(matches!(
            &ended[1].1,
            ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::WaitEnded { end: WaitEnd::Expired, .. }, .. } }
                if *agent == ceo
        ));
    }

    #[test]
    fn what_reaches_another_agent_ends_no_wait_and_a_settled_log_has_nothing_to_reconcile() {
        let (state, ceo, _) = waiting_chief();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let unrelated = ProjectEvent::PreviewSet {
            url: "http://x".into(),
        };
        assert!(settle(&state, &vec![(Actor::Daemon, unrelated)], &clock).is_empty());
        let other = state
            .agents()
            .map(|a| a.id)
            .find(|a| *a != ceo && state.agent(*a).unwrap().waits.is_empty())
            .expect("an agent with no wait");
        let message = InboxItem::Message {
            message: x100_core::id::MessageId::from_u128(900),
        };
        assert!(settle(&state, &vec![deliver(&clock, other, message)], &clock).is_empty());
        assert!(reconcile(&state, &clock).is_empty());
    }
}
