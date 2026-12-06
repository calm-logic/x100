//! The builder's controls: pause and resume a project, stop a task or an agent, and start stopped
//! work again. Each is decided from the folded state and recorded before anything is ended, so a
//! daemon that dies part-way still holds what the builder asked when it starts again. No agent
//! tool reaches any of them.

use std::collections::BTreeSet;

use x100_core::control::{Stop, StopTarget};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::task::TaskState;
use x100_core::time::Clock;

use crate::builder::Refused;
use crate::ctx::Events;
use crate::settle::deliver;

pub(crate) fn pause(state: &ProjectState) -> Result<Events, Refused> {
    if state.is_paused() {
        return Err(Refused::WrongState("the project is paused already".into()));
    }
    Ok(vec![(Actor::Builder, ProjectEvent::Paused)])
}

pub(crate) fn resume(state: &ProjectState) -> Result<Events, Refused> {
    if !state.is_paused() {
        return Err(Refused::WrongState("the project is not paused".into()));
    }
    Ok(vec![(Actor::Builder, ProjectEvent::Resumed)])
}

/// The stop of `target`, and its delegators told, in one append. A task's delegator outside what
/// is stopped finds the stop in its inbox and wakes to it; the builder, when it is the delegator,
/// sees it among what waits for it. What another stop already holds is refused, naming that
/// stop, so each piece of work is held by one stop and starting that one again lifts it once. A
/// stop that holds the chief tells the builder in the chat what that means.
pub(crate) fn stop(
    state: &ProjectState,
    clock: &dyn Clock,
    target: StopTarget,
) -> Result<(Stop, Events), Refused> {
    let held = match target {
        StopTarget::Task(task) => state.stop_covering(task),
        StopTarget::Agent(agent) => state.stop_holding(agent),
    };
    if let Some(by) = held {
        return Err(Refused::WrongState(format!(
            "that is held by the stop of {} already: start that again to go on",
            match by.stop.target {
                StopTarget::Task(t) => format!("task {t}"),
                StopTarget::Agent(a) => format!("agent {a}"),
            }
        )));
    }
    let tops: Vec<TaskId> = match target {
        StopTarget::Task(task) => match state.task(task).map(|t| &t.state) {
            None => return Err(Refused::NotFound(format!("no task {task}"))),
            Some(_) if worked_on(state, task).is_some() => vec![task],
            Some(other) => {
                return Err(Refused::WrongState(format!(
                    "task {task} is {}: only work its worker has the turn on can be stopped",
                    other.name()
                )));
            }
        },
        StopTarget::Agent(agent) => match state.agent(agent) {
            None => return Err(Refused::NotFound(format!("no agent {agent}"))),
            Some(a) if a.state == x100_core::agent::AgentState::Retired => {
                return Err(Refused::WrongState(format!("{agent} is retired")));
            }
            Some(a) => a.open_tasks.clone(),
        },
    };
    let tasks = in_progress_under(state, &tops);
    let mut agents: Vec<AgentId> = Vec::new();
    if let StopTarget::Agent(agent) = target {
        agents.push(agent);
    }
    for task in &tasks {
        if let Some(a) = worked_on(state, *task)
            && !agents.contains(&a)
        {
            agents.push(a);
        }
    }
    let stop = Stop {
        target,
        agents,
        tasks,
    };
    let mut events = vec![(Actor::Builder, ProjectEvent::Stopped(stop.clone()))];
    for task in &tops {
        if let Some(a) = state
            .task(*task)
            .map(|t| &t.state)
            .and_then(TaskState::assignment)
            && let Party::Agent(delegator) = a.delegator
            && !stop.agents.contains(&delegator)
        {
            events.push(deliver(
                clock,
                delegator,
                InboxItem::Stopped { task: *task },
            ));
        }
    }
    if state
        .project()
        .is_some_and(|p| stop.agents.contains(&p.ceo))
    {
        events.push(crate::route::notice(
            clock,
            "You stopped the project lead and the work under it. It reads nothing you write and starts no \
             turn until you start it again, from the list of what needs you; what you write waits \
             in its inbox until then."
                .into(),
        ));
    }
    Ok((stop, events))
}

pub(crate) fn start_again(state: &ProjectState, target: StopTarget) -> Result<Events, Refused> {
    if !state.stops().contains_key(&target) {
        return Err(Refused::WrongState("that is not stopped".into()));
    }
    Ok(vec![(
        Actor::Builder,
        ProjectEvent::StartedAgain { target },
    )])
}

/// The agent at work on `task`: its worker while the turn is its, or once x100 started it on the
/// task still Pending.
fn worked_on(state: &ProjectState, task: TaskId) -> Option<AgentId> {
    let t = state.task(task)?;
    match &t.state {
        TaskState::Pending(a) if t.scheduled == Some(a.assignee) => Some(a.assignee),
        s => s.worked_by(),
    }
}

/// `tops` and every task in progress below them, each once, the tops first.
fn in_progress_under(state: &ProjectState, tops: &[TaskId]) -> Vec<TaskId> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut next: Vec<TaskId> = tops.to_vec();
    next.reverse();
    while let Some(task) = next.pop() {
        if !seen.insert(task) {
            continue;
        }
        let Some(record) = state.task(task) else {
            continue;
        };
        if worked_on(state, task).is_some() {
            out.push(task);
        }
        next.extend(record.children.iter().rev().copied());
    }
    out
}

#[cfg(test)]
mod tests {
    use x100_core::testing::fernleaf;
    use x100_core::time::FakeClock;

    use super::*;

    /// Stopping an agent holds it and the assignees of every task in progress under the tasks it
    /// holds; the agents under it that work on other things carry on, and its delegator is told.
    #[test]
    fn an_agent_stop_covers_its_tasks_branches_and_their_assignees() {
        let f = fernleaf();
        let s = ProjectState::fold(&f.log).unwrap();
        let clock = FakeClock::new(f.log.last().unwrap().at);
        let (stop, events) = stop(&s, &clock, StopTarget::Agent(f.tech)).unwrap();
        let held = s.agent(f.tech).unwrap().open_tasks.clone();
        assert!(!held.is_empty(), "Tech holds work in Fernleaf");
        assert_eq!(stop.agents[0], f.tech);
        for task in &held {
            assert!(stop.tasks.contains(task));
        }
        // Every task covered is its worker's to work on, and its worker is held.
        for task in &stop.tasks {
            let Some(a) = worked_on(&s, *task) else {
                panic!("{task} is not its worker's turn");
            };
            assert!(stop.agents.contains(&a));
        }
        assert!(
            stop.agents.contains(&f.backend),
            "Backend works on the API under Tech"
        );
        assert!(!stop.agents.contains(&f.ceo));
        // The chief, which delegated Tech's work, is told.
        let told = events.iter().any(|(_, e)| {
            matches!(e, ProjectEvent::Agent { agent, event: x100_core::agent::AgentEvent::Delivered { what: InboxItem::Stopped { .. }, .. } } if *agent == f.ceo)
        });
        assert!(told);
        // Only work in progress can be stopped by its task.
        let done = s
            .tasks()
            .find(|t| matches!(t.state, TaskState::Done(..)))
            .unwrap()
            .task
            .id;
        assert!(super::stop(&s, &clock, StopTarget::Task(done)).is_err());
    }

    /// A stop of what another stop holds is refused, so starting the first again lifts the work
    /// once; a stop of the chief tells the builder what it means.
    #[test]
    fn what_a_stop_holds_is_not_stopped_twice_and_stopping_the_chief_says_what_that_means() {
        let f = fernleaf();
        let mut b = x100_core::testing::LogBuilder::after(f.log.clone());
        let clock = FakeClock::new(f.log.last().unwrap().at);
        let (_, events) = stop(b.state(), &clock, StopTarget::Agent(f.tech)).unwrap();
        for (by, e) in events {
            b.push(by, e);
        }
        let covered = b.state().stop_holding(f.tech).unwrap().stop.tasks.clone();
        for task in covered {
            let refused = stop(b.state(), &clock, StopTarget::Task(task));
            assert!(
                matches!(&refused, Err(Refused::WrongState(why)) if why.contains("held by the stop of agent")),
                "{task}: {refused:?}"
            );
        }
        assert!(stop(b.state(), &clock, StopTarget::Agent(f.backend)).is_err());
        assert!(stop(b.state(), &clock, StopTarget::Agent(f.tech)).is_err());

        let s = ProjectState::fold(&f.log).unwrap();
        let (stop, events) = stop(&s, &clock, StopTarget::Agent(f.ceo)).unwrap();
        assert!(stop.agents.contains(&f.ceo));
        let said = events.iter().any(|(_, e)| {
            matches!(e, ProjectEvent::MessageSent(m) if m.route == x100_core::message::Route::DaemonToBuilder
                && m.body.contains("start it again"))
        });
        assert!(said, "the builder is told how to go on");
        let (_, events) = super::stop(&s, &clock, StopTarget::Agent(f.tech)).unwrap();
        assert!(
            !events
                .iter()
                .any(|(_, e)| matches!(e, ProjectEvent::MessageSent(_))),
            "a stop that holds a lead and not the project lead says nothing in the chat"
        );
    }
}
