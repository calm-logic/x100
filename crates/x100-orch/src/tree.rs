//! Where a new task may go in the tree, the rules `raise_task`, `delegate` and `update_task`
//! share. Only the chief and leads raise tasks: every task at the top of the tree (chief only)
//! names one or more parts or line items of the project's specs it serves, and every other task
//! sits under one (and may also link to specific spec line items), so nothing in the list is
//! detached from what the project is for.

use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, SpecId, TaskId};
use x100_core::spec::{ItemLookupError, SpecKind, SpecPart};
use x100_core::task::{Level, Output};

/// What a new task is and what it leaves behind, the checks `raise_task` and `delegate` share:
/// it names at least one output, says its level, and that level fits under its parent's.
///
/// The output check is structural: `produces` takes only the four kinds of artifact, so there
/// is no value a model can give for a decision or for tidying the tree. It cannot tell whether
/// the work will really leave what the call names: a task that asks the builder something and
/// names `files` passes, and is caught only by the rule in the start pack and by review.
pub(crate) fn what_it_is(
    state: &ProjectState,
    parent: Option<TaskId>,
    level: Option<Level>,
    produces: &[Output],
) -> Result<Level, String> {
    if produces.is_empty() {
        return Err(NOT_A_TASK.into());
    }
    let level = level.ok_or(SAY_THE_LEVEL)?;
    fits(state, level, parent)?;
    Ok(level)
}

/// Whether a task of `level` may sit under `parent`, or why not.
pub(crate) fn fits(
    state: &ProjectState,
    level: Level,
    parent: Option<TaskId>,
) -> Result<(), String> {
    let above = parent.and_then(|p| state.task(p));
    if level.fits_under(above.map(|p| p.level)) {
        return Ok(());
    }
    let under = match above {
        Some(p) => format!(
            "under {} {} ({}), which is {}",
            p.code(),
            p.task.id,
            p.task.title,
            article(p.level)
        ),
        None => "at the top of the tree".to_owned(),
    };
    Err(format!(
        "{} cannot go {under}. {SHAPES}",
        capitalised(article(level))
    ))
}

/// "an epic", "a story", "a task".
pub(crate) fn article(level: Level) -> &'static str {
    match level {
        Level::Epic => "an epic",
        Level::Story => "a story",
        Level::Task => "a task",
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The rule a task that names no output is refused with, in the owner's words (PRD-90).
pub(crate) const NOT_A_TASK: &str = "A task is work that results in output artifacts: name in \
     `produces` what this one will leave behind, one or more of `code`, `files`, `recording` and \
     `deploy`. If it leaves none, it is not a task. To get a decision or information from the \
     builder, ask in chat: the chief asks with `message`, and anyone else asks its manager in a \
     comment or its report. Curating specs or tasks (relinking, retitling, re-levelling, \
     discarding, tidying the roadmap, rewording a spec) is not a task either: the chief does it \
     directly with its own tools.";

/// The rule a task that names no level is refused with.
const SAY_THE_LEVEL: &str = "Say what the task is in `level`, by what it holds, never by where it \
     sits: `epic` for work that covers several stories, now or as expected; `story` for one \
     change a user sees; `task` for one piece of work, under a story, under another task, or on \
     its own (\"fix the flaky tests\" is a plain task).";

/// The shapes a tree may take.
pub(crate) const SHAPES: &str = "An epic is only ever at the top of the tree; a story goes at the \
     top or under an epic; a task goes under a story, under another task, or at the top on its \
     own, never straight under an epic, whose parts are stories.";

/// Combines a single optional `serves` and a list of `spec_links` into one ordered list.
pub(crate) fn combine_links(serves: Option<&SpecPart>, extra: &[SpecPart]) -> Vec<SpecPart> {
    let mut out = Vec::with_capacity(usize::from(serves.is_some()) + extra.len());
    if let Some(p) = serves {
        out.push(p.clone());
    }
    out.extend(extra.iter().cloned());
    out
}

/// Where a raised task goes: its parent, and the validated spec parts/line items it serves.
pub(crate) fn raised(
    state: &ProjectState,
    by: AgentId,
    parent: Option<TaskId>,
    links: &[SpecPart],
    spec_ids: &[SpecId],
) -> Result<(Option<TaskId>, Vec<SpecPart>), String> {
    if is_worker(state, by) {
        return Err(ONLY_MANAGERS_RAISE.into());
    }
    let links = spec_parts(state, links)?;
    for id in spec_ids {
        if state.spec_entity(*id).is_none() {
            return Err(format!("there is no specification {id}"));
        }
    }
    let Some(parent) = parent else {
        return match (is_chief(state, by), links.is_empty()) {
            (false, _) => Err(not_at_the_top(state, by)),
            (true, true) if spec_ids.is_empty() => Err(TOP_NEEDS_A_SPEC.into()),
            (true, false) => Ok((None, links)),
        };
    };
    if state.task(parent).is_none() {
        return Err(format!("there is no task {parent} to put it under"));
    }
    Ok((Some(parent), links))
}

/// Validates and canonicalizes every spec link in `parts`, deduplicating in order.
pub(crate) fn spec_parts(
    state: &ProjectState,
    parts: &[SpecPart],
) -> Result<Vec<SpecPart>, String> {
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let canonical = spec_part(state, part)?;
        if !out.contains(&canonical) {
            out.push(canonical);
        }
    }
    Ok(out)
}

/// The part or line item of a spec as it is written now, or why it cannot be named.
pub(crate) fn spec_part(state: &ProjectState, part: &SpecPart) -> Result<SpecPart, String> {
    let name = spec_name(part.spec);
    let Some(spec) = state.spec(part.spec) else {
        return Err(format!(
            "The {name} is not written yet, so no work can serve a part of it. Write it with \
             `write_spec` first, then name the section or line item this work is for."
        ));
    };
    let headings = spec.spec.headings();
    let section = match part
        .section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => match spec.spec.section(s) {
            Some(found) => Some(found.to_owned()),
            None => {
                return Err(format!(
                    "The {name} has no section \"{s}\". Its headings are: {}. Name one of them, \
                     or revise the {name} with `write_spec` to add the part this work is for.",
                    quoted(&headings)
                ));
            }
        },
        None => None,
    };

    if let Some(raw_item) = part
        .item
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match spec.spec.resolve_item(section.as_deref(), raw_item) {
            Ok(found) => {
                return Ok(SpecPart {
                    spec: part.spec,
                    section: section.or_else(|| found.section.map(str::to_owned)),
                    item: Some(found.text.to_owned()),
                });
            }
            Err(ItemLookupError::Ambiguous(matches)) => {
                let choices: Vec<String> = matches
                    .iter()
                    .take(6)
                    .map(|m| match m.section {
                        Some(h) => format!("\"{}\" (under \"{}\")", clip_item(m.text), h),
                        None => format!("\"{}\"", clip_item(m.text)),
                    })
                    .collect();
                return Err(format!(
                    "\"{raw_item}\" matches more than one line item in the {name}: {}. Give the \
                     section heading or a more specific item code or text.",
                    choices.join(", ")
                ));
            }
            Err(ItemLookupError::NotFound) => {
                let available: Vec<String> = spec
                    .spec
                    .items()
                    .into_iter()
                    .filter(|i| match section.as_deref() {
                        Some(sec) => i.section == Some(sec),
                        None => true,
                    })
                    .take(8)
                    .map(|i| match i.code {
                        Some(c) => format!("\"{c}\" ({})", clip_item(i.text)),
                        None => format!("\"{}\"", clip_item(i.text)),
                    })
                    .collect();
                let where_in = match &section {
                    Some(sec) => format!("section \"{sec}\" of the {name}"),
                    None => format!("the {name}"),
                };
                if available.is_empty() {
                    return Err(format!(
                        "{where_in} has no bullet or numbered line items matching \"{raw_item}\". \
                         Omit `item` to link to the section, or revise the {name} with \
                         `write_spec` to add concrete line items."
                    ));
                }
                return Err(format!(
                    "{where_in} has no line item matching \"{raw_item}\". Available items: {}. \
                     Use `read_spec` to inspect the full {name}, or revise it with `write_spec`.",
                    available.join(", ")
                ));
            }
        }
    }

    match section {
        Some(found) => Ok(SpecPart {
            spec: part.spec,
            section: Some(found),
            item: None,
        }),
        None if headings.is_empty() => Ok(SpecPart {
            spec: part.spec,
            section: None,
            item: None,
        }),
        None => Err(format!(
            "Name the section (or a specific line item in `item`) of the {name} this work serves. \
             Its headings are: {}.",
            quoted(&headings)
        )),
    }
}

fn clip_item(text: &str) -> String {
    match text.char_indices().nth(60) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

const TOP_NEEDS_A_SPEC: &str = "A task at the top of the tree names the part(s) or line item(s) \
     of the project's specs it serves, so nothing in the list is detached from what the project \
     is for. Give `spec_links` (or `serves`): the spec, and its section heading and/or specific \
     line item. Work that is part of another task goes under that task with `parent` instead.";

const ONLY_MANAGERS_RAISE: &str = "Only managers (chief, leads, and manager workers) raise \
     tasks. The steps of your own work are progress on your task: note them with `update_task`. \
     If you find a bug or follow-up outside your task, comment on your task thread (or include it \
     in your `report`) so your manager can raise a task if needed.";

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
    !state.project().is_some_and(|p| p.team.is_manager(agent))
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
