//! "No agent waits forever, and none sleeps through its inbox: every wait has a deadline, and
//! anything that reaches the inbox ends it."
//!
//! An agent waits on its inbox, with a deadline that is a job. Time passes, the scheduler fires
//! the deadline, and things reach the agent's inbox, or another agent's. Each job event goes
//! through the real job machine, and the real `Wait::ended_by` decides whether an event ends the
//! wait. When a wait ends, its deadline job is cancelled.

use stateright::{Model, Property};

use super::{is_terminal, prove, refute};
use crate::agent::AgentEvent;
use crate::event::ProjectEvent;
use crate::id::{AgentId, InboxItemId, JobId, WaitId};
use crate::inbox::InboxItem;
use crate::job::{self, JobEvent, JobState, Schedule};
use crate::party::Actor;
use crate::time::Timestamp;
use crate::wait::{Wait, WaitEnd};

type EndedBy = fn(&Wait, AgentId, &ProjectEvent) -> Option<WaitEnd>;

const WAITER: AgentId = AgentId::from_u128(1);
const OTHER: AgentId = AgentId::from_u128(2);
const DEADLINE: JobId = JobId::from_u128(2);
const END_OF_TIME: u64 = 6;

struct Waiting {
    ended_by: EndedBy,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct State {
    now: u64,
    deadline: JobState,
    open: bool,
    /// Something reached the waiter's inbox while the wait was open.
    arrived: bool,
    end: Option<WaitEnd>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Tick,
    FireDeadline,
    Deliver(AgentId),
}

fn wait() -> Wait {
    Wait {
        id: WaitId::from_u128(1),
        deadline: Timestamp::from_millis(4),
        deadline_job: DEADLINE,
    }
}

fn delivered(to: AgentId) -> ProjectEvent {
    ProjectEvent::Agent {
        agent: to,
        event: AgentEvent::Delivered {
            item: InboxItemId::from_u128(1),
            what: InboxItem::Message {
                message: crate::id::MessageId::from_u128(1),
            },
        },
    }
}

impl Model for Waiting {
    type State = State;
    type Action = Step;

    fn init_states(&self) -> Vec<State> {
        vec![State {
            now: 0,
            deadline: JobState::initial(&Schedule::Once {
                at: wait().deadline,
            }),
            open: true,
            arrived: false,
            end: None,
        }]
    }

    fn actions(&self, s: &State, actions: &mut Vec<Step>) {
        if s.now < END_OF_TIME {
            actions.push(Step::Tick);
        }
        actions.push(Step::FireDeadline);
        // At most one delivery to each agent keeps the state space finite.
        if s.open && !s.arrived {
            actions.push(Step::Deliver(WAITER));
        }
        actions.push(Step::Deliver(OTHER));
    }

    fn next_state(&self, s: &State, step: Step) -> Option<State> {
        let mut s = s.clone();
        let event = match step {
            Step::Tick => {
                s.now += 1;
                return Some(s);
            }
            Step::FireDeadline => {
                let event = JobEvent::Fired {
                    at: Timestamp::from_millis(s.now),
                };
                s.deadline = job::next(&s.deadline, &event).ok()?;
                ProjectEvent::Job {
                    job: DEADLINE,
                    event,
                }
            }
            Step::Deliver(to) => {
                if to == WAITER && s.open {
                    s.arrived = true;
                }
                delivered(to)
            }
        };
        if s.open
            && let Some(end) = (self.ended_by)(&wait(), WAITER, &event)
        {
            s.open = false;
            s.end = Some(end);
            if let Ok(cancelled) =
                job::next(&s.deadline, &JobEvent::Cancelled { by: Actor::Daemon })
            {
                s.deadline = cancelled;
            }
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(
                "every open wait has a deadline still to fire",
                |_, s: &State| !s.open || matches!(s.deadline, JobState::Scheduled { .. }),
            ),
            Property::always(
                "anything that reaches the inbox ends the wait",
                |_, s: &State| !s.open || !s.arrived,
            ),
            Property::always(
                "no wait is open when nothing more can happen",
                |m, s: &State| !s.open || !is_terminal(m, s),
            ),
            Property::sometimes("something arrives", |_, s: &State| {
                s.end == Some(WaitEnd::Arrived)
            }),
            Property::sometimes("a wait expires", |_, s: &State| {
                s.end == Some(WaitEnd::Expired)
            }),
        ]
    }
}

/// Bug: only a delivery of the kind it once waited on ends a wait, so a message sleeps.
fn ignores_messages(wait: &Wait, agent: AgentId, event: &ProjectEvent) -> Option<WaitEnd> {
    match event {
        ProjectEvent::Agent {
            event:
                AgentEvent::Delivered {
                    what: InboxItem::Message { .. },
                    ..
                },
            ..
        } => None,
        _ => wait.ended_by(agent, event),
    }
}

#[test]
fn no_agent_waits_forever_or_sleeps_through_its_inbox() {
    prove(
        "wait",
        Waiting {
            ended_by: Wait::ended_by,
        },
    );
}

#[test]
fn a_wait_left_open_by_a_message_is_caught() {
    refute(
        "wait with bug ignores_messages",
        Waiting {
            ended_by: ignores_messages,
        },
        "anything that reaches the inbox ends the wait",
    );
}
