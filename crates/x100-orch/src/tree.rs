use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};

pub(crate) fn raised(
    state: &ProjectState,
    by: AgentId,
    parent: Option<TaskId>,
    specs_on: bool,
    linked: bool,
) -> Result<Option<TaskId>, String> {
    if is_worker(state, by) {
        return Err(ONLY_MANAGERS_RAISE.into());
    }
    let Some(parent) = parent else {
        return match (is_lead(state, by), specs_on && !linked) {
            (false, _) => Err(not_at_the_top(state, by)),
            (true, true) => Err(TOP_NEEDS_A_SPEC.into()),
            (true, false) => Ok(None),
        };
    };
    parent_task(state, parent)?;
    Ok(Some(parent))
}

pub(crate) fn parent_task(
    state: &ProjectState,
    parent: TaskId,
) -> Result<&x100_core::fold::TaskRecord, String> {
    let task = state
        .task(parent)
        .ok_or_else(|| format!("there is no task {parent} to put it under"))?;
    if matches!(task.state, x100_core::task::TaskState::Cancelled(..)) {
        return Err(format!(
            "task {parent} is cancelled. Choose another parent."
        ));
    }
    Ok(task)
}

const TOP_NEEDS_A_SPEC: &str = "A task at the top of the tree links the heading(s) of the \
     project's spec files it is for, so nothing in the list is detached from what the project is \
     for. Give `specs`: each a `path#anchor` link such as `specs/product.md#signup`. Work that is \
     part of another task goes under that task with `parent` instead.";

const ONLY_MANAGERS_RAISE: &str = "Only managers (the project lead, team leads and manager workers) raise \
     tasks. The steps of your own work are progress on your task: note them with `update_task`. \
     If you find a bug or follow-up outside your task, comment on your task thread (or include it \
     in your `report`) so your manager can raise a task if needed.";

fn not_at_the_top(state: &ProjectState, agent: x100_core::id::AgentId) -> String {
    let head = "Only the project lead opens work at the top of the tree. Raise it under the task it \
                belongs to with `parent`";
    let epic = state
        .current_task(agent)
        .and_then(|t| state.ancestry(t.task.id).last().copied())
        .and_then(|e| state.task(e));
    match epic {
        Some(e) => format!(
            "{head}: your task is part of {} ({}), so an idea about that work goes there.",
            e.task.id, e.task.title
        ),
        None => format!("{head}, or tell your delegator about it in your report."),
    }
}

fn is_lead(state: &ProjectState, agent: x100_core::id::AgentId) -> bool {
    state.project().is_some_and(|p| p.lead == agent)
}

fn is_worker(state: &ProjectState, agent: x100_core::id::AgentId) -> bool {
    !state.project().is_some_and(|p| p.team.is_manager(agent))
}
