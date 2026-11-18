//! Where a new task may go in the tree, the rules the builder's requests and the agents' tools
//! share. Every task at the top of the tree names the part of a spec it serves, and every other
//! task sits under one, so nothing in the list is detached from what the project is for. The
//! steps of a worker's own work are progress on its task, never tasks of their own.

use x100_core::agent::Position;
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::party::Party;
use x100_core::spec::{SpecKind, SpecPart};

/// Where a raised task goes: its parent, or the spec part it serves at the top, or both.
pub(crate) fn raised(
    state: &ProjectState,
    by: Party,
    parent: Option<TaskId>,
    serves: Option<&SpecPart>,
) -> Result<(Option<TaskId>, Option<SpecPart>), String> {
    let serves = serves.map(|p| spec_part(state, p)).transpose()?;
    let Some(parent) = parent else {
        return match (by, serves) {
            (Party::Agent(a), _) if !is_chief(state, a) => Err(not_at_the_top(state, a)),
            (_, None) => Err(TOP_NEEDS_A_SPEC.into()),
            (_, Some(part)) => Ok((None, Some(part))),
        };
    };
    if state.task(parent).is_none() {
        return Err(format!("there is no task {parent} to put it under"));
    }
    if let Party::Agent(a) = by
        && is_worker(state, a)
        && state.holds_branch(a, parent)
    {
        return Err(OWN_STEPS.into());
    }
    Ok((Some(parent), serves))
}

/// The part of a spec as it is written now, or why it cannot be named.
pub(crate) fn spec_part(state: &ProjectState, part: &SpecPart) -> Result<SpecPart, String> {
    let name = spec_name(part.spec);
    let Some(spec) = state.spec(part.spec) else {
        return Err(format!(
            "The {name} is not written yet, so no work can serve a part of it. Write it with \
             `write_spec` first, then name the heading of the part this work is for."
        ));
    };
    let headings = spec.spec.headings();
    match part.section.as_deref() {
        Some(s) => match spec.spec.section(s) {
            Some(found) => Ok(SpecPart {
                spec: part.spec,
                section: Some(found.to_owned()),
            }),
            None => Err(format!(
                "The {name} has no section \"{s}\". Its headings are: {}. Name one of them, or \
                 revise the {name} with `write_spec` to add the part this work is for.",
                quoted(&headings)
            )),
        },
        None if headings.is_empty() => Ok(part.clone()),
        None => Err(format!(
            "Name the section of the {name} this work serves in `section`, by its heading: {}.",
            quoted(&headings)
        )),
    }
}

const TOP_NEEDS_A_SPEC: &str = "A task at the top of the tree names the part of a spec it \
     serves, so nothing in the list is detached from what the project is for. Give `serves`: \
     the spec, and the heading of its section. Work that is part of another task goes under \
     that task with `parent` instead.";

const OWN_STEPS: &str = "That task is part of your own work, and the steps of your own work \
     are progress on your task, not tasks: note them with `update_task`. To hand a part of \
     your task to another worker, `delegate` it. Raise a task only for work outside yours, such \
     as a bug you found elsewhere, under the task it belongs to.";

/// Why an agent other than the chief cannot open work at the top, with the task its own work is
/// part of, which is where an idea of its usually belongs.
fn not_at_the_top(state: &ProjectState, agent: x100_core::id::AgentId) -> String {
    let head = "Only the chief opens work at the top of the tree. Raise it under the task it \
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

fn is_chief(state: &ProjectState, agent: x100_core::id::AgentId) -> bool {
    state.project().is_some_and(|p| p.ceo == agent)
}

fn is_worker(state: &ProjectState, agent: x100_core::id::AgentId) -> bool {
    matches!(
        state.project().and_then(|p| p.team.position(agent)),
        Some(Position::Worker { .. })
    )
}

fn spec_name(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "BRD",
        SpecKind::Prd => "PRD",
        SpecKind::Add => "ADD",
    }
}

fn quoted(headings: &[&str]) -> String {
    headings
        .iter()
        .map(|h| format!("\"{h}\""))
        .collect::<Vec<_>>()
        .join(", ")
}
