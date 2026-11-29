//! Curating the tree of work: `discard_task` and `set_level`. Tidying tasks is a manager's own
//! work, done with these tools and never raised as a task (PRD-90).

use std::collections::BTreeMap;

use x100_core::event::ProjectEvent;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{Level, TaskEvent, TaskState};
use x100_core::tool::LevelChange;

use super::{At, Plan, Refusal, who};

/// Whether the caller may curate `task`: the chief curates the whole tree; another manager the
/// tasks in a branch it holds, and the planned ones it would hand out.
fn may_curate(at: &At, task: TaskId) -> bool {
    let me = at.id();
    at.is_ceo()
        || at.state.holds_branch(me, task)
        || at
            .state
            .task(task)
            .is_some_and(|t| at.state.hands_out(t.task.parent) == Some(me))
}

fn not_yours(at: &At, task: TaskId) -> String {
    let owner = at.state.task_owner(task).map_or_else(
        || "the chief".to_owned(),
        |a| who(at.state, Party::Agent(a)),
    );
    format!(
        "task {} is not in a branch you hold: {owner} curates it. Tell them in a comment on its \
         thread if it should change.",
        named(at, task)
    )
}

/// `T-007 tsk_... ("title")`, as refusals name a task.
fn named(at: &At, task: TaskId) -> String {
    match at.state.task(task) {
        Some(t) => format!("{} {task} (\"{}\")", t.code(), t.task.title),
        None => task.to_string(),
    }
}

/// Discards a planned task, with the planned tasks under it, or a task the caller holds for the
/// builder, once nothing under it is still open. It leaves the roadmap, and the reason stays in
/// the log.
pub(super) fn discard(at: &At, task: TaskId, reason: &str) -> Result<Plan, Refusal> {
    let me = at.id();
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("say why the task is discarded in `reason`: the log keeps it".into());
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    if at.state.reflection_of(task).is_some() {
        return Err("a reflection ends with its own report, not a discard".into());
    }
    match &rec.state {
        TaskState::NewIdea => {
            if !may_curate(at, task) {
                return Err(not_yours(at, task));
            }
        }
        TaskState::InProgress(a) if a.assignee == me => {
            if a.handed_from.is_some() {
                return Err(format!(
                    "task {} was handed on to you, so its report goes back to whoever handed it: \
                     `report` it failed with your reason instead",
                    named(at, task)
                ));
            }
            if a.delegator != Party::Builder {
                return Err(format!(
                    "task {} was delegated to you by {}, who decides on it: `report` it failed \
                     with your reason instead",
                    named(at, task),
                    who(at.state, a.delegator)
                ));
            }
        }
        TaskState::InProgress(a) => {
            return Err(format!(
                "task {} is in progress with {}: only a planned task, or one you hold yourself, \
                 is discarded. Ask its holder in a comment on its thread, or wait for its report \
                 and discard it with `review`",
                named(at, task),
                who(at.state, Party::Agent(a.assignee))
            ));
        }
        TaskState::InReview(..) => {
            return Err(format!(
                "task {} is reported: its delegator discards it with `review`",
                named(at, task)
            ));
        }
        other => {
            return Err(format!(
                "task {} is {}: only a planned task, or one you hold yourself, is discarded",
                named(at, task),
                other.name()
            ));
        }
    }
    // What is under it goes with it if it is only planned; anything begun must end first.
    let mut planned = Vec::new();
    let mut stack: Vec<TaskId> = rec.children.clone();
    while let Some(t) = stack.pop() {
        let Some(below) = at.state.task(t) else {
            continue;
        };
        match &below.state {
            TaskState::NewIdea => planned.push(t),
            s if s.is_finished() => {}
            s => {
                return Err(format!(
                    "task {} under it is {}: discard only a task with nothing open under it. \
                     Let that work end first, or discard it once it is reported",
                    named(at, t),
                    s.name()
                ));
            }
        }
        stack.extend(below.children.iter().copied());
    }
    if matches!(rec.state, TaskState::InProgress(_))
        && rec.children.iter().any(|c| {
            at.state
                .task(*c)
                .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
        })
    {
        return Err(format!(
            "work under task {} is done and accepted, so it is not discarded: report it with \
             what was done",
            named(at, task)
        ));
    }
    let events = std::iter::once(task)
        .chain(planned)
        .map(|t| {
            (
                Actor::Agent(me),
                ProjectEvent::Task {
                    task: t,
                    event: TaskEvent::Discarded {
                        reason: reason.to_owned(),
                    },
                },
            )
        })
        .collect();
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

/// Sets the levels of one or more tasks together, then checks every task whose level, or whose
/// parent's, changed against the shapes a tree may take.
pub(super) fn set_level(at: &At, levels: &[LevelChange]) -> Result<Plan, Refusal> {
    if levels.is_empty() {
        return Err("name at least one task and its new level in `levels`".into());
    }
    let mut wanted: BTreeMap<TaskId, Level> = BTreeMap::new();
    for c in levels {
        let rec = at
            .state
            .task(c.task)
            .ok_or_else(|| format!("there is no task {}", c.task))?;
        if matches!(rec.state, TaskState::Discarded) {
            return Err(format!("task {} is discarded", named(at, c.task)));
        }
        if !may_curate(at, c.task) {
            return Err(not_yours(at, c.task));
        }
        if wanted.insert(c.task, c.level).is_some() {
            return Err(format!("task {} is named twice", named(at, c.task)));
        }
    }
    let level_of = |t: TaskId| {
        wanted
            .get(&t)
            .copied()
            .or_else(|| at.state.task(t).map(|r| r.level))
    };
    for (&t, &level) in &wanted {
        let rec = at.state.task(t).expect("checked above");
        let above = rec.task.parent.and_then(&level_of);
        if !level.fits_under(above) {
            let under = match rec.task.parent {
                Some(p) => format!(
                    "under {}, which would be {}",
                    named(at, p),
                    crate::tree::article(above.unwrap_or(Level::Task))
                ),
                None => "at the top of the tree".to_owned(),
            };
            return Err(format!(
                "task {} cannot be {} {under}. {} Re-level the tasks around it in the same call.",
                named(at, t),
                crate::tree::article(level),
                crate::tree::SHAPES
            ));
        }
        for c in &rec.children {
            let Some(child) = at.state.task(*c) else {
                continue;
            };
            if matches!(child.state, TaskState::Discarded) {
                continue;
            }
            let theirs = level_of(*c).unwrap_or(child.level);
            if !theirs.fits_under(Some(level)) {
                return Err(format!(
                    "task {} cannot be {}: {} under it would be {} straight under it. {} \
                     Re-level the tasks around it in the same call.",
                    named(at, t),
                    crate::tree::article(level),
                    named(at, *c),
                    crate::tree::article(theirs),
                    crate::tree::SHAPES
                ));
            }
        }
    }
    let events = wanted
        .into_iter()
        .filter(|(t, l)| at.state.task(*t).is_some_and(|r| r.level != *l))
        .map(|(task, level)| {
            (
                Actor::Agent(at.id()),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::LevelSet(level),
                },
            )
        })
        .collect();
    Ok(Plan {
        events,
        ..Plan::default()
    })
}
