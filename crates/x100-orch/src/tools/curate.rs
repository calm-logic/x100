use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::fold::TaskRecord;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{TaskEvent, TaskState, task_code};
use x100_core::task_search::{self, TaskFilter, TaskStatus};

use super::{At, Plan, Refusal, reviewer, who};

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
        "reviewer": reviewer(at.state, task.task.id),
        "progress": task.progress,
        "parent": parent.map(|(n, p)| json!({ "number": task_code(n), "task": p.task.id })),
        "subtasks": subtasks,
        "specs": at.state.shown_specs(task),
        "attachments": task.task.attachments,
        "merged": task.merged,
        "thread_ref": task.task.id.to_string(),
        "thread": task.thread,
    });
    Ok(Plan {
        task_read: Some(task.task.id),
        reply: Some(record.to_string()),
        ..Plan::default()
    })
}

fn assignee(at: &At, task: &TaskRecord) -> Option<serde_json::Value> {
    if task.assigned_to_builder {
        return Some(json!({"role":"builder"}));
    }
    let agent = task.state.assignment()?.assignee;
    let name = at.state.agent(agent).map(|a| a.name.clone());
    Some(json!({ "agent": agent, "name": name }))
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
    if !at.is_lead() && !reviewer && !at.state.holds_branch(me, task) && owner != Some(me) {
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
        let started = matches!(r.state, TaskState::InProgress(_) | TaskState::InReview(..));
        if started && by != Actor::Agent(a.assignee) {
            events.push(crate::settle::deliver(
                clock,
                a.assignee,
                x100_core::inbox::InboxItem::Task { task: t },
            ));
        }
        events.extend(nothing_lands(state, clock, t, a));
    }
    Ok(events)
}

pub(crate) fn nothing_lands(
    state: &x100_core::fold::ProjectState,
    clock: &dyn x100_core::time::Clock,
    task: TaskId,
    a: &x100_core::task::Assignment,
) -> crate::ctx::Events {
    let handed = a.handed_from.as_deref().map(|from| {
        crate::settle::deliver(
            clock,
            from.assignee,
            x100_core::inbox::InboxItem::Task { task },
        )
    });
    let discarded = state
        .task_branches(task)
        .filter(|b| b.worker == a.assignee && b.status == x100_core::codebase::BranchStatus::Active)
        .map(|b| {
            (
                Actor::Daemon,
                ProjectEvent::BranchUpdated {
                    branch: b.id,
                    head: b.head.clone(),
                    status: Some(x100_core::codebase::BranchStatus::Discarded),
                },
            )
        });
    handed.into_iter().chain(discarded).collect()
}
