use x100_client::review::total;
use x100_client::waiting::{detail, label, open, title};
use x100_core::comment::Said;
use x100_core::fold::{DaemonState, ProjectState, Waiting, WaitingKind};
use x100_core::id::{ProjectId, TaskId};
use x100_proto::{ChangeTotal, WaitingItem, WaitingList};

use crate::gateway::scope::asks_for_a_path;
use crate::hub::Hub;

const MAX_CHARS: usize = 4_000;

pub fn list(hub: &Hub) -> WaitingList {
    let daemon = hub.log.state();
    let mut waiting: Vec<WaitingItem> = daemon
        .projects()
        .filter(|(_, held)| !held.archived)
        .filter_map(|(id, _)| Some((id, hub.project(id)?)))
        .flat_map(|(id, store)| store.log.with_state(|p| of_project(id, p, &daemon)))
        .collect();
    Waiting::sort_oldest_first(&mut waiting, |item| (item.project, &item.waiting));
    WaitingList { waiting }
}

fn of_project(id: ProjectId, project: &ProjectState, daemon: &DaemonState) -> Vec<WaitingItem> {
    open(project, daemon)
        .into_iter()
        .map(|waiting| item(id, project, daemon, waiting))
        .collect()
}

fn item(
    id: ProjectId,
    project: &ProjectState,
    daemon: &DaemonState,
    waiting: Waiting,
) -> WaitingItem {
    let held = match waiting.kind {
        WaitingKind::Held { action, .. } => project.action(action),
        _ => None,
    };
    let classified = held.and_then(|a| a.classification.as_ref());
    let (title, title_cut) = shorten(title(Some(project), daemon, &waiting));
    let (detail, detail_cut) = match waiting.kind {
        WaitingKind::Merge { task, .. } => reported(project, task),
        _ => detail(Some(project), daemon, &waiting),
    }
    .map(shorten)
    .unzip();
    WaitingItem {
        project: id,
        name: project.project().map(|p| p.name().to_owned()),
        label: label(&waiting).to_owned(),
        title,
        detail,
        why: classified.map(|c| c.why.clone()),
        risk: classified.map(|c| c.risk),
        asks_for_a_path: held.is_some_and(|a| asks_for_a_path(&a.action)),
        cut: title_cut || detail_cut.unwrap_or(false),
        waiting,
    }
}

fn reported(project: &ProjectState, task: TaskId) -> Option<String> {
    let thread = &project.task(task)?.thread;
    let report = thread.iter().rev().find_map(|entry| match &entry.said {
        Said::Report { report, .. } => Some(report),
        _ => None,
    })?;
    let Some(change) = &report.change else {
        return Some(report.summary.clone());
    };
    let changed = ChangeTotal {
        files: change.total_files as usize,
        added: change.added.into(),
        removed: change.removed.into(),
    };
    Some(format!("{}\n{}", total(changed, 0, 1), report.summary))
}

fn shorten(mut text: String) -> (String, bool) {
    let Some((end, _)) = text.char_indices().nth(MAX_CHARS) else {
        return (text, false);
    };
    text.truncate(end);
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_over_the_limit_says_that_it_ends_early() {
        let whole = "\u{e9}".repeat(MAX_CHARS);
        assert_eq!(shorten(whole.clone()), (whole.clone(), false));
        assert_eq!(shorten(format!("{whole}x")), (whole, true));
    }
}
