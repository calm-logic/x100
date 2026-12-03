//! The coverage a completed report carries: each requirement of the ask, met or not, how it was
//! checked and what shows it. A report that leaves out a spec item its task links is refused, as
//! one on page work with no recording is ([`super::evidence`]): a reviewer once accepted work
//! that missed half the ask because nothing listed the ask's parts.

use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::task::Covered;

use super::Refusal;

/// A spec item a task links, by the names a coverage entry may give it.
struct Required {
    shown: String,
    names: Vec<String>,
}

fn normal(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The spec items task `task` links itself, as it links them now, each with the names that match
/// it. A link to a whole
/// document names no requirement to check: the chief's first task links the BRD it starts by
/// writing.
fn required(state: &ProjectState, task: TaskId) -> Vec<Required> {
    let Some(t) = state.task(task) else {
        return Vec::new();
    };
    let mut out: Vec<Required> = t
        .spec_links()
        .into_iter()
        .filter(|part| part.section.is_some() || part.item.is_some())
        .map(|part| {
            let mut names = vec![part.to_string(), part.short_label()];
            if let Some(item) = &part.item {
                names.push(item.clone());
            }
            Required {
                shown: part.to_string(),
                names,
            }
        })
        .collect();
    for id in t.spec_ids() {
        let mut names = vec![id.to_string()];
        let mut shown = id.to_string();
        if let Some(rec) = state.spec_entity(*id) {
            if let Some(code) = &rec.spec.code {
                names.push(code.clone());
                shown = format!("{code} ({id})");
            }
            names.push(rec.spec.title.clone());
        }
        out.push(Required { shown, names });
    }
    out
}

/// Refuses a completed report whose `coverage` leaves out a spec item the task links, or names
/// evidence the project does not have.
pub(super) fn check(
    state: &ProjectState,
    task: TaskId,
    coverage: &[Covered],
) -> Result<(), Refusal> {
    for (n, c) in coverage.iter().enumerate() {
        if c.requirement.trim().is_empty() {
            return Err(format!("coverage entry {} names no requirement", n + 1));
        }
        if let Some(missing) = c.evidence.iter().find(|e| state.evidence(**e).is_none()) {
            return Err(format!(
                "coverage entry {} ({}) names evidence {missing}, which this project does not \
                 have: give the `evi_` id `add_evidence` or `record_evidence` returned",
                n + 1,
                c.requirement
            ));
        }
    }
    let given: Vec<String> = coverage
        .iter()
        .filter_map(|c| c.spec.as_deref())
        .map(normal)
        .collect();
    let missing: Vec<String> = required(state, task)
        .into_iter()
        .filter(|r| !r.names.iter().any(|n| given.contains(&normal(n))))
        .map(|r| r.shown)
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the report's `coverage` leaves out spec items task {task} links: {}. Report with \
         `report` and give each its own `coverage` entry, with `spec` naming it as written here, \
         whether it is met, how you checked it with inputs of your own, and the evidence that \
         shows it. One that is not met is reported as not met, not left out.",
        missing
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}
