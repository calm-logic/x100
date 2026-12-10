use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};

pub(crate) fn raised(
    state: &ProjectState,
    by: AgentId,
    parent: Option<TaskId>,
    unlinked_specs: &[crate::specs::SpecFile],
) -> Result<Option<TaskId>, String> {
    let Some(parent) = parent else {
        if !state.is_lead(by) {
            return Err(not_at_the_top(state, by));
        }
        return match unlinked_specs {
            [] => Ok(None),
            files => Err(top_needs_a_spec(files)),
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

fn top_needs_a_spec(files: &[crate::specs::SpecFile]) -> String {
    let named: Vec<String> = files.iter().map(|f| format!("`{}`", f.path)).collect();
    format!(
        "A task at the top of the tree links the heading(s) of the project's spec files it is \
         for, so nothing in the list is detached from what the project is for. The spec files \
         are {}. Give `specs`: each a `path#anchor` link such as `{}#{}`. To link a heading \
         that is not written yet, write it in your checkout, commit it on your branch and raise \
         the task again; the spec lands on main with the task's merge. Work that is part of \
         another task goes under that task with `parent` instead.",
        named.join(", "),
        files[0].path,
        files[0].anchor
    )
}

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
