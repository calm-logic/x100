//! Finding and reading tasks, cancelling and reassigning them. Numbers are the roadmap's: opening order.

use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::fold::TaskRecord;
use x100_core::id::{AgentId, TaskId};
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
                "review": m.task.state.review().map(|r| r.words()),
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
        "review": task.state.review().map(|r| r.words()),
        "shown_as": task_search::status_words(at.state, task),
        "priority": task.priority,
        "size": task.size,
        "requestor": who(at.state, task.task.raised_by),
        "assignee": assignee(at, task),
        "reviewer": task.state.assignment().map(|a| who(at.state, a.reviewer())),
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
    if task.assigned_to_builder {
        return Some(json!({"role":"builder"}));
    }
    let agent = task.state.assignment()?.assignee;
    let role = at.state.agent(agent).map(|a| a.role.clone());
    Some(json!({ "agent": agent, "role": role }))
}

pub(super) fn cancel(at: &At, task: TaskId, reason: &str) -> Result<Plan, Refusal> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("say why the task is cancelled in `reason`: the log keeps it".into());
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    let me = at.id();
    let owner = at.state.hands_out(rec.task.parent);
    let reviewer = rec
        .state
        .assignment()
        .is_some_and(|a| a.delegated_by(Party::Agent(me)));
    if !at.is_ceo() && !reviewer && !at.state.holds_branch(me, task) && owner != Some(me) {
        let owner = owner.map_or_else(
            || "the project lead".to_owned(),
            |a| who(at.state, Party::Agent(a)),
        );
        return Err(format!(
            "task {task} is outside your branches. Ask {owner} on its thread."
        ));
    }

    let events = cancel_events(at.state, at.ctx.clock, Actor::Agent(me), task, reason)?;
    Ok(Plan {
        events,
        interrupt: rec.state.worked_by().filter(|id| *id != me),
        ..Plan::default()
    })
}

pub(crate) fn cancel_events(
    state: &x100_core::fold::ProjectState,
    clock: &dyn x100_core::time::Clock,
    by: Actor,
    task: TaskId,
    reason: &str,
) -> Result<crate::ctx::Events, Refusal> {
    let rec = state.task(task).ok_or_else(|| format!("no task {task}"))?;
    if rec.state.is_finished() {
        return Err(format!(
            "task {task} is {}: only a task before Done is cancelled",
            rec.state.name()
        ));
    }
    if rec.state.approved() {
        return Err(format!(
            "task {task} is approved and x100 is merging it: it cannot be cancelled now"
        ));
    }
    // Everything under it that nobody started goes with it; work under way is cancelled first.
    let mut cancelled = vec![task];
    let mut stack = rec.children.clone();
    while let Some(id) = stack.pop() {
        let Some(child) = state.task(id) else {
            continue;
        };
        match child.state {
            TaskState::Open | TaskState::Pending(_) => cancelled.push(id),
            ref s if s.is_finished() => {}
            _ => {
                return Err(format!(
                    "task {id} under {task} is {}: cancel it first, or wait for it",
                    child.state.name()
                ));
            }
        }
        stack.extend(child.children.iter().copied());
    }

    let mut events: crate::ctx::Events = Vec::new();
    for t in cancelled {
        let Some(r) = state.task(t) else { continue };
        if r.assigned_to_builder && matches!(by, Actor::Agent(_)) {
            return Err(format!("task {t} is assigned to the builder"));
        }
        events.push((
            by,
            ProjectEvent::Task {
                task: t,
                event: TaskEvent::Cancelled {
                    reason: reason.to_owned(),
                },
            },
        ));
        let Some(a) = r.state.assignment() else {
            continue;
        };
        // A worker that started it is told; one that had not is not disturbed.
        let started = matches!(r.state, TaskState::InProgress(_) | TaskState::InReview(..));
        if started && by != Actor::Agent(a.assignee) {
            events.push(crate::settle::deliver(
                clock,
                a.assignee,
                x100_core::inbox::InboxItem::Task { task: t },
            ));
        }
        // A task handed on is back with the agent that handed it, to do itself.
        if let Some(from) = a.handed_from.as_deref() {
            events.push(crate::settle::deliver(
                clock,
                from.assignee,
                x100_core::inbox::InboxItem::Task { task: t },
            ));
        }
        for b in state.task_branches(t).filter(|b| {
            b.worker == a.assignee && b.status == x100_core::codebase::BranchStatus::Active
        }) {
            events.push((
                Actor::Daemon,
                ProjectEvent::BranchUpdated {
                    branch: b.id,
                    head: b.head.clone(),
                    status: Some(x100_core::codebase::BranchStatus::Discarded),
                },
            ));
        }
    }
    Ok(events)
}

/// `reassign_task`: the task goes to `to` with its status kept, and `to` takes over its branch.
/// x100 starts `to` on it ([`x100_core::fold::ProjectState::promotions`]).
pub(super) fn reassign(at: &At, task: TaskId, to: AgentId) -> Result<Plan, Refusal> {
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    let Some(a) = rec.state.assignment().filter(|_| !rec.state.is_finished()) else {
        return Err(format!(
            "task {task} is {}: only an assigned task before Done is reassigned. Assign an \
             Open one with `delegate`",
            rec.state.name()
        ));
    };
    let me = at.id();
    if a.reviewer() != Party::Agent(me) && !at.is_ceo() {
        return Err(format!(
            "you do not review task {task}: its reviewer, {}, or the project lead reassigns it",
            who(at.state, a.reviewer())
        ));
    }
    if a.assignee == to {
        return Err(format!(
            "task {task} is already {}'s",
            who(at.state, Party::Agent(to))
        ));
    }
    at.live_agent(to)?;
    if !at.is_ceo() && !at.is_my_child(to) {
        return Err(format!(
            "{} is not one of your workers: give it to one of your own",
            who(at.state, Party::Agent(to))
        ));
    }
    if rec.state.approved() {
        return Err(format!(
            "task {task} is approved and x100 is merging it: there is no work left to give"
        ));
    }
    Ok(Plan {
        events: vec![(
            Actor::Agent(me),
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reassigned { assignee: to },
            },
        )],
        ..Plan::default()
    })
}
