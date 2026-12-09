use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::spec::{self, SpecLink};
use x100_core::task::Covered;

use super::Refusal;
use crate::specs::Texts;

fn required(state: &ProjectState, task: TaskId) -> Vec<&SpecLink> {
    state
        .task(task)
        .map(|t| state.shown_specs(t).iter().collect())
        .unwrap_or_default()
}

fn covers(texts: Option<&Texts>, link: &SpecLink, given: &SpecLink) -> bool {
    if link.path() != given.path() {
        return false;
    }
    if link.anchor().eq_ignore_ascii_case(given.anchor()) {
        return true;
    }
    texts
        .and_then(|t| t.files.get(link.path()))
        .into_iter()
        .flatten()
        .flatten()
        .any(|text| {
            let hs = spec::headings(text);
            matches!(
                (spec::find(&hs, link.anchor()), spec::find(&hs, given.anchor())),
                (Some(a), Some(b)) if a == b
            )
        })
}

pub(super) fn check(
    state: &ProjectState,
    task: TaskId,
    coverage: &[Covered],
    texts: Option<&Result<Texts, String>>,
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
    let required = required(state, task);
    if required.is_empty() {
        return Ok(());
    }
    let mut given = Vec::new();
    for (n, c) in coverage.iter().enumerate() {
        let Some(named) = c.spec.as_deref() else {
            continue;
        };
        let link = SpecLink::parse(named.trim()).map_err(|_| {
            format!(
                "coverage entry {} ({}) names spec `{named}`, which is not a `path#anchor`: name \
                 the heading with its file, as the task links it",
                n + 1,
                c.requirement
            )
        })?;
        given.push(link);
    }
    let texts = texts.and_then(|t| t.as_ref().ok());
    let missing: Vec<String> = required
        .into_iter()
        .filter(|link| !given.iter().any(|g| covers(texts, link, g)))
        .map(ToString::to_string)
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the report's `coverage` leaves out spec headings task {task} links: {}. Report with \
         `report` and give each its own `coverage` entry, with `spec` naming its `path#anchor` \
         as written here, \
         whether it is met, how you checked it with inputs of your own, and the evidence that \
         shows it. One that is not met is reported as not met, not left out.",
        missing
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}
