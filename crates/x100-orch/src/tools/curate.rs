//! Planned tasks are numbered from the same opening order as the roadmap.

use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{TaskEvent, TaskState, task_code};

use super::{At, Plan, Refusal, who};

pub(super) fn list_planned(at: &At) -> Plan {
    let tasks: Vec<_> = at
        .state
        .opened_tasks()
        .into_iter()
        .enumerate()
        .filter(|(_, rec)| rec.state == TaskState::NewIdea)
        .map(|(i, rec)| {
            json!({
                "number": task_code(i + 1),
                "task": rec.task.id,
                "title": rec.task.title,
                "parent": rec.task.parent,
            })
        })
        .collect();
    Plan {
        reply: Some(json!({ "tasks": tasks }).to_string()),
        ..Plan::default()
    }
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
    if rec.state != TaskState::NewIdea {
        return Err(format!(
            "task {task} is {}: only a planned task can be discarded with `discard_task`",
            rec.state.name()
        ));
    }
    let me = at.id();
    let owner = at.state.hands_out(rec.task.parent);
    if !at.is_ceo() && !at.state.holds_branch(me, task) && owner != Some(me) {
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
            TaskState::Discarded => {}
            _ => {
                return Err(format!(
                    "task {id} under {task} is {}. Only a branch of planned work can be discarded.",
                    child.state.name()
                ));
            }
        }
        stack.extend(child.children.iter().copied());
    }

    Ok(Plan {
        events: planned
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
            .collect(),
        ..Plan::default()
    })
}
