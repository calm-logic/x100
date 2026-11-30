//! The same priority change for manager tools and builder requests.

use x100_core::capacity::Priority;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::TaskEvent;
use x100_core::time::Clock;

use crate::ctx::Events;
use crate::settle::deliver;

pub(crate) fn change(
    state: &ProjectState,
    clock: &dyn Clock,
    by: Party,
    task: TaskId,
    priority: Priority,
) -> Result<Events, String> {
    let rec = state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    let project = state.project().ok_or("the project has no team")?;
    let assignment = rec.state.assignment();
    let delegator = assignment
        .map(|a| a.delegator)
        .or_else(|| state.hands_out(rec.task.parent).map(Party::Agent));
    let creator = assignment.is_none() && rec.task.raised_by == by;
    let allowed = match by {
        Party::Builder => true,
        Party::Agent(agent) => {
            project.team.is_manager(agent)
                && (Some(by) == delegator
                    || creator
                    || state.task_owner(task).is_some_and(|owner| {
                        owner != agent && project.team.is_within(owner, agent)
                    }))
        }
    };
    if !allowed {
        return Err(format!(
            "only the builder, task {task}'s delegator, or a manager above its assignee can change its priority"
        ));
    }
    if rec.priority == priority {
        return Ok(Vec::new());
    }
    let mut events = vec![(
        by.into(),
        ProjectEvent::Task {
            task,
            event: TaskEvent::PrioritySet(priority),
        },
    )];
    if let Some(assignment) = rec.state.assignment() {
        events.push(deliver(
            clock,
            assignment.assignee,
            InboxItem::PriorityChanged {
                task,
                by,
                before: rec.priority,
                priority,
            },
        ));
    }
    Ok(events)
}
