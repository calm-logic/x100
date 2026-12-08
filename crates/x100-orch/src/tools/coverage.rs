use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::spec::SpecLink;
use x100_core::task::Covered;

use super::Refusal;

fn normal(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn required(state: &ProjectState, task: TaskId) -> Vec<&SpecLink> {
    if !state.project().is_some_and(|p| p.settings.specs) {
        return Vec::new();
    }
    state
        .task(task)
        .map(|t| t.task.specs.iter().collect())
        .unwrap_or_default()
}

fn names(link: &SpecLink) -> [String; 3] {
    [
        link.to_string(),
        format!("#{}", link.anchor()),
        link.anchor().to_owned(),
    ]
}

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
        .filter(|link| !names(link).iter().any(|n| given.contains(&normal(n))))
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
