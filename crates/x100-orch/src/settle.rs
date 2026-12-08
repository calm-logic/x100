use std::collections::BTreeSet;

use x100_core::agent::AgentEvent;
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

pub(crate) fn settle(state: &ProjectState, batch: &Events, clock: &dyn Clock) -> Events {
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

pub(crate) fn reconcile(state: &ProjectState, clock: &dyn Clock) -> Events {
    let mut out = Vec::new();
    for (agent, wait) in open_waits(state) {
        let expired = matches!(
            state.job(wait.deadline_job).map(|j| j.state),
            None | Some(JobState::Done | JobState::Cancelled)
        );
        if expired {
            close(state, agent, wait, WaitEnd::Expired, true, clock, &mut out);
        }
    }
    out
}

fn open_waits(state: &ProjectState) -> impl Iterator<Item = (AgentId, &Wait)> {
    state
        .agents()
        .flat_map(|a| a.waits.values().map(move |w| (a.id, w)))
}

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

    fn waiting_lead() -> (ProjectState, AgentId, Wait) {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).unwrap();
        let wait = state
            .agent(f.lead)
            .unwrap()
            .waits
            .values()
            .next()
            .expect("the project lead waits")
            .clone();
        (state, f.lead, wait)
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
        let (state, lead, _) = waiting_lead();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let message = InboxItem::Message {
            message: x100_core::id::MessageId::from_u128(900),
        };
        let ended = settle(&state, &vec![deliver(&clock, lead, message)], &clock);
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
        let (state, lead, wait) = waiting_lead();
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
                if *agent == lead
        ));
    }

    #[test]
    fn what_reaches_another_agent_ends_no_wait() {
        let (state, lead, _) = waiting_lead();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let unrelated = ProjectEvent::PreviewSet {
            url: "http://x".into(),
        };
        assert!(settle(&state, &vec![(Actor::Daemon, unrelated)], &clock).is_empty());
        let other = state
            .agents()
            .map(|a| a.id)
            .find(|a| *a != lead && state.agent(*a).unwrap().waits.is_empty())
            .expect("an agent with no wait");
        let message = InboxItem::Message {
            message: x100_core::id::MessageId::from_u128(900),
        };
        assert!(settle(&state, &vec![deliver(&clock, other, message)], &clock).is_empty());
    }

    #[test]
    fn a_settled_log_has_nothing_to_reconcile() {
        let (state, _, _) = waiting_lead();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        assert!(reconcile(&state, &clock).is_empty());
    }
}
