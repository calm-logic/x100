//! Finding and reading tasks, and discarding planned ones. Numbers are the roadmap's: opening order.

use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::fold::TaskRecord;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{TaskEvent, TaskState, task_code};
use x100_core::task_search::{self, TaskFilter, TaskStatus};

use super::{At, Plan, Refusal, who};

/// `search_tasks`: the matches of the shared filter, in opening order, each with its roadmap
/// number, and how many there were in all.
pub(super) fn search(at: &At, filter: &TaskFilter) -> Result<Plan, Refusal> {
    let found = task_search::search(at.state, filter)?;
    let matches: Vec<_> = found
        .matches
        .iter()
        .map(|m| {
            json!({
                "number": m.code(),
                "task": m.task.task.id,
                "title": m.task.task.title,
                "status": TaskStatus::of(at.state, m.task).name(),
                "priority": m.task.priority,
                "size": m.task.size,
                "parent": m.task.task.parent,
                "assignee": assignee(at, m.task),
            })
        })
        .collect();
    Ok(Plan {
        reply: Some(json!({ "matches": matches, "total": found.total }).to_string()),
        ..Plan::default()
    })
}

/// `read_task`: one task in full, by its id or its number, with its whole thread.
pub(super) fn read(at: &At, reference: &str) -> Result<Plan, Refusal> {
    let numbered = task_search::find(at.state, reference)?;
    let task = numbered.task;
    let subtasks: Vec<_> = task
        .children
        .iter()
        .filter_map(|id| at.state.task(*id))
        .map(|sub| {
            json!({
                "task": sub.task.id,
                "title": sub.task.title,
                "status": TaskStatus::of(at.state, sub).name(),
            })
        })
        .collect();
    let parent = task
        .task
        .parent
        .and_then(|p| Some((task_search::number_of(at.state, p)?, at.state.task(p)?)));
    let record = json!({
        "number": numbered.code(),
        "task": task.task.id,
        "title": task.task.title,
        "ask": task.task.ask,
        "status": TaskStatus::of(at.state, task).name(),
        "priority": task.priority,
        "size": task.size,
        "requestor": who(at.state, task.task.raised_by),
        "assignee": assignee(at, task),
        "progress": task.progress,
        "parent": parent.map(|(n, p)| json!({ "number": task_code(n), "task": p.task.id })),
        "subtasks": subtasks,
        "spec_ids": task.task.spec_ids,
        "spec_links": task.task.spec_links(),
        "attachments": task.task.attachments,
        "merged": task.merged,
        "thread": task.thread,
    });
    Ok(Plan {
        reply: Some(record.to_string()),
        ..Plan::default()
    })
}

/// The agent a task is assigned to, by id and role, or `None` for a planned task.
fn assignee(at: &At, task: &TaskRecord) -> Option<serde_json::Value> {
    let agent = task.state.assignment()?.assignee;
    let role = at.state.agent(agent).map(|a| a.role.clone());
    Some(json!({ "agent": agent, "role": role }))
}

pub(super) fn discard(at: &At, task: TaskId, reason: &str) -> Result<Plan, Refusal> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("say why the task is discarded in `reason`: the log keeps it".into());
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    // A queued task was given out, but nothing of it was delivered or begun.
    let queued = match &rec.state {
        TaskState::NewIdea => None,
        TaskState::Queued(a) => Some(a),
        other => {
            return Err(format!(
                "task {task} is {}: only a planned or a queued task can be discarded with \
                 `discard_task`",
                other.name()
            ));
        }
    };
    let me = at.id();
    let owner = at.state.hands_out(rec.task.parent);
    let delegated = queued.is_some_and(|a| a.delegator == Party::Agent(me));
    if !at.is_ceo() && !delegated && !at.state.holds_branch(me, task) && owner != Some(me) {
        let owner = owner.map_or_else(
            || "the chief".to_owned(),
            |a| who(at.state, Party::Agent(a)),
        );
        return Err(format!(
            "task {task} is outside your branches. Ask {owner} on its thread."
        ));
    }

    // The whole branch leaves the roadmap. Preserve any work that was taken up.
    let mut planned = vec![task];
    let mut stack = rec.children.clone();
    while let Some(id) = stack.pop() {
        let Some(child) = at.state.task(id) else {
            continue;
        };
        match child.state {
            TaskState::NewIdea => planned.push(id),
            TaskState::Discarded(None) => {}
            _ => {
                return Err(format!(
                    "task {id} under {task} is {}. Only a branch of planned work can be discarded.",
                    child.state.name()
                ));
            }
        }
        stack.extend(child.children.iter().copied());
    }

    let mut events: crate::ctx::Events = planned
        .into_iter()
        .map(|task| {
            (
                Actor::Agent(me),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::Discarded {
                        reason: reason.to_owned(),
                    },
                },
            )
        })
        .collect();
    // A task handed on and still queued is back with the agent that handed it, to do itself.
    if let Some(from) = queued.and_then(|a| a.handed_from.as_deref()) {
        events.push(crate::settle::deliver(
            at.ctx.clock,
            from.assignee,
            x100_core::inbox::InboxItem::Task { task },
        ));
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}
