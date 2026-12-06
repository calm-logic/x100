//! Where a new task may go in the tree, the rules `raise_task`, `delegate` and `update_task`
//! share. Only the chief and leads raise tasks: every task at the top of the tree (chief only)
//! names one or more parts or line items of the project's specs it serves, and every other task
//! sits under one (and may also link to specific spec line items), so nothing in the list is
//! detached from what the project is for.

use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, SpecId, TaskId};
use x100_core::spec::{ItemLookupError, SpecKind, SpecPart};
use x100_core::tool::SpecRef;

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
    unresolved: bool,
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
        return match (is_chief(state, by), links.is_empty() && spec_ids.is_empty()) {
            (false, _) => Err(not_at_the_top(state, by)),
            // A reference that matched nothing is kept for correction, on the task, and the
            // link is required when the chief takes the task up: see `top_needs_a_link`.
            (true, true) if !unresolved => Err(TOP_NEEDS_A_SPEC.into()),
            (true, _) => Ok((None, links)),
        };
    };
    parent_task(state, parent)?;
    Ok((Some(parent), links))
}

/// A task that can have new work under it.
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

/// The first-class specifications an agent named, by id (`spc_...`) or by code (`PRD-105`, in any
/// case), as they are written now. A code is looked up among every spec there is, including a
/// legacy spec's items and one written earlier in the same turn, and it must name exactly one.
pub(crate) fn resolve_spec_refs(
    state: &ProjectState,
    named: &[SpecRef],
) -> Result<Vec<SpecId>, String> {
    let mut out: Vec<SpecId> = Vec::with_capacity(named.len());
    for name in named {
        let text = name.0.trim();
        let id = if let Ok(id) = text.parse::<SpecId>() {
            state
                .spec_entity(id)
                .map(|s| s.spec.id)
                .ok_or_else(|| format!("there is no specification {text}"))?
        } else {
            let found: Vec<SpecId> = state
                .spec_entities()
                .filter(|s| {
                    s.spec
                        .code
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(text))
                })
                .map(|s| s.spec.id)
                .collect();
            match found.as_slice() {
                [one] => *one,
                [] => return Err(format!("there is no specification with the code {text}")),
                _ => {
                    return Err(format!(
                        "the code {text} names more than one specification: name it by its id"
                    ));
                }
            }
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// The part or line item of a spec as it is written now, or why it cannot be named.
pub(crate) fn spec_part(state: &ProjectState, part: &SpecPart) -> Result<SpecPart, String> {
    resolve_part(state, part).map_err(|e| match e {
        PartError::NoItem(why) | PartError::Other(why) => why,
    })
}

/// Why a spec part could not be named: nothing matched its line item (which may be a reference
/// to a specification of its own, or one to correct), or anything else.
enum PartError {
    NoItem(String),
    Other(String),
}

impl From<String> for PartError {
    fn from(why: String) -> Self {
        PartError::Other(why)
    }
}

/// What `raise_task` made of the spec references it was given.
#[derive(Debug, Default)]
pub(crate) struct Linked {
    pub parts: Vec<SpecPart>,
    /// First-class specifications that a reference named by code or title.
    pub ids: Vec<SpecId>,
    /// References that matched nothing, kept for correction, each with what the lookup offered
    /// in their place (the line items available in that part of the spec).
    pub unresolved: Vec<(String, String)>,
}

/// The loose forms of a name, letters and digits only: `PRD 105`, `prd-105` and `PRD105` are one.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Resolves each spec reference of a raised task. A part that names a section or line item is
/// resolved as it is for any link. A line item that matches nothing may be the id, the code or the
/// full title of a specification of the named document: exact first, then the same with case and
/// punctuation ignored, taken only when exactly one specification matches. Several that match are
/// listed for the caller to choose from, and one that matches none is kept for correction.
pub(crate) fn link_specs(state: &ProjectState, links: &[SpecPart]) -> Result<Linked, String> {
    let mut out = Linked::default();
    for part in links {
        let raw = part.item.as_deref().map(str::trim).unwrap_or_default();
        let doc = x100_core::id::SpecDocId::legacy(part.spec);
        let named: Vec<_> = state
            .spec_entities()
            .filter(|r| r.spec.doc == doc)
            .collect();
        // An exact id of a specification of this document is that specification, before any
        // reading of the line item, whose looser steps may match its text as part of another's.
        // An exact code is the line item's own, which the lookup reads first.
        let exact: Vec<_> = named
            .iter()
            .filter(|r| !raw.is_empty() && r.spec.id.to_string() == raw)
            .collect();
        if let [one] = exact.as_slice() {
            if !out.ids.contains(&one.spec.id) {
                out.ids.push(one.spec.id);
            }
            continue;
        }
        let why = match resolve_part(state, part) {
            Ok(found) => {
                if !out.parts.contains(&found) {
                    out.parts.push(found);
                }
                continue;
            }
            Err(PartError::Other(why)) => return Err(why),
            Err(PartError::NoItem(why)) => why,
        };
        let loose: Vec<_> = named
            .iter()
            .filter(|r| {
                let want = squash(raw);
                !want.is_empty()
                    && (r.spec.code.as_deref().is_some_and(|c| squash(c) == want)
                        || squash(&r.spec.title) == want)
            })
            .collect();
        match loose.as_slice() {
            [one] => {
                if !out.ids.contains(&one.spec.id) {
                    out.ids.push(one.spec.id);
                }
            }
            // Nothing matched: the reference is kept, with what the lookup offered in its place.
            [] => out.unresolved.push((raw.to_owned(), why)),
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .map(|r| {
                        format!(
                            "{} ({})",
                            r.spec.code.as_deref().unwrap_or("no code"),
                            r.spec.id
                        )
                    })
                    .collect();
                return Err(format!(
                    "\"{raw}\" names more than one specification in the {}: {}. Name one by \
                     its id in `spec_ids`.",
                    spec_name(part.spec),
                    choices.join(", ")
                ));
            }
        }
    }
    Ok(out)
}

fn resolve_part(state: &ProjectState, part: &SpecPart) -> Result<SpecPart, PartError> {
    let name = spec_name(part.spec);
    let Some(spec) = state.spec(part.spec) else {
        return Err(PartError::Other(format!(
            "The {name} is not written yet, so no work can serve a part of it. Write it with \
             `write_spec` first, then name the section or line item this work is for."
        )));
    };
    let headings = spec.spec.headings();
    let section = match part
        .section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => match spec.spec.sections_named(s).as_slice() {
            [(_, found)] => Some((*found).to_owned()),
            [] => {
                return Err(PartError::Other(format!(
                    "The {name} has no section \"{s}\". Its headings are: {}. Name one of them, \
                     or revise the {name} with `write_spec` to add the part this work is for.",
                    quoted(&headings)
                )));
            }
            many => {
                let at: Vec<String> = many
                    .iter()
                    .map(|(line, h)| format!("\"{h}\" at line {line}"))
                    .collect();
                return Err(PartError::Other(format!(
                    "\"{s}\" names {} headings of the {name}: {}. Rename one with `write_spec`, \
                     or name the line item itself in `item`.",
                    many.len(),
                    at.join(", ")
                )));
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
                return Err(PartError::Other(format!(
                    "\"{raw_item}\" matches more than one line item in the {name}: {}. Give the \
                     section heading or a more specific item code or text.",
                    choices.join(", ")
                )));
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
                    return Err(PartError::NoItem(format!(
                        "{where_in} has no bullet or numbered line items matching \"{raw_item}\". \
                         Omit `item` to link to the section, or revise the {name} with \
                         `write_spec` to add concrete line items."
                    )));
                }
                return Err(PartError::NoItem(format!(
                    "{where_in} has no line item matching \"{raw_item}\". Available items: {}. \
                     Use `read_spec` to inspect the full {name}, or revise it with `write_spec`.",
                    available.join(", ")
                )));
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
        None => Err(PartError::Other(format!(
            "Name the section (or a specific line item in `item`) of the {name} this work serves. \
             Its headings are: {}.",
            quoted(&headings)
        ))),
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

const ONLY_MANAGERS_RAISE: &str = "Only managers (the project lead, team leads and manager workers) raise \
     tasks. The steps of your own work are progress on your task: note them with `update_task`. \
     If you find a bug or follow-up outside your task, comment on your task thread (or include it \
     in your `report`) so your manager can raise a task if needed.";

/// Why an agent other than the chief cannot open work at the top, with the task its own work is
/// part of, which is where an idea of its usually belongs.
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
