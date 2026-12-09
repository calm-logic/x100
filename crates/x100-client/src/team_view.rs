use std::collections::{BTreeMap, BTreeSet};

use x100_core::fold::{ProjectState, RunPhase, RunRow};
use x100_core::id::{AgentId, RunId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRow {
    pub agent: AgentId,
    pub run: RunId,
    pub name: String,
    pub title: String,
    pub phase: RunPhase,
    pub depth: usize,
    pub idle: bool,
    pub continues: Option<RunId>,
}

pub fn hierarchy(project: &ProjectState, expanded: bool) -> (Vec<TeamRow>, bool) {
    lineage(project.run_rows(), expanded)
}

pub fn lineage(runs: Vec<RunRow>, expanded: bool) -> (Vec<TeamRow>, bool) {
    let known: BTreeSet<RunId> = runs.iter().map(|r| r.run.id).collect();
    let parent = |r: &RunRow| r.run.parent.filter(|p| known.contains(p));
    let mut children: BTreeMap<Option<RunId>, Vec<&RunRow>> = BTreeMap::new();
    for r in &runs {
        children.entry(parent(r)).or_default().push(r);
    }
    let mut short: BTreeSet<RunId> = BTreeSet::new();
    let by_id: BTreeMap<RunId, &RunRow> = runs.iter().map(|r| (r.run.id, r)).collect();
    for r in runs.iter().filter(|r| r.ended.is_none()) {
        let mut at = Some(r);
        while let Some(row) = at.filter(|row| short.insert(row.run.id)) {
            at = parent(row).and_then(|p| by_id.get(&p).copied());
        }
    }
    let more = short.len() < runs.len();
    let shown = if expanded { known.clone() } else { short };
    let mut out = Vec::new();
    let mut pending: Vec<(&RunRow, usize)> = roots(&children, None)
        .into_iter()
        .rev()
        .map(|r| (r, 0))
        .collect();
    while let Some((r, depth)) = pending.pop() {
        if !shown.contains(&r.run.id) {
            continue;
        }
        out.push(TeamRow {
            agent: r.run.agent,
            run: r.run.id,
            name: r.name.clone(),
            title: r.title.clone(),
            phase: r.phase,
            depth,
            idle: !matches!(
                r.phase,
                RunPhase::Opened | RunPhase::Working | RunPhase::Waiting
            ),
            continues: r.run.continues,
        });
        pending.extend(
            roots(&children, Some(r.run.id))
                .into_iter()
                .rev()
                .map(|c| (c, depth + 1)),
        );
    }
    (out, more)
}

fn roots<'a>(
    children: &BTreeMap<Option<RunId>, Vec<&'a RunRow>>,
    of: Option<RunId>,
) -> Vec<&'a RunRow> {
    children.get(&of).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth_by_parents(project: &ProjectState, run: RunId) -> usize {
        let mut depth = 0;
        let mut at = project.run(run).and_then(|r| r.run.parent);
        while let Some(p) = at {
            depth += 1;
            at = project.run(p).and_then(|r| r.run.parent);
        }
        depth
    }

    #[test]
    fn the_team_table_indents_each_run_under_the_run_that_delegated_it() {
        let fixture = x100_core::testing::fernleaf();
        let project = ProjectState::fold(&fixture.log).unwrap();
        let (all, _) = hierarchy(&project, true);
        assert_eq!(all.len(), project.run_rows().len());
        assert!(all.iter().any(|r| r.depth >= 2), "{all:#?}");
        for row in &all {
            assert_eq!(row.depth, depth_by_parents(&project, row.run), "{row:?}");
            let task = project.run(row.run).unwrap().run.task;
            if let Some(task) = task {
                assert_eq!(row.title, project.task(task).unwrap().task.title);
            }
        }
        for (i, row) in all.iter().enumerate().skip(1) {
            let parent = project.run(row.run).unwrap().run.parent;
            if let Some(parent) = parent {
                let at = all.iter().position(|r| r.run == parent).unwrap();
                assert!(at < i, "{row:?} comes after its delegator");
            }
        }
    }

    #[test]
    fn the_short_table_keeps_open_runs_and_the_runs_above_them() {
        let fixture = x100_core::testing::fernleaf();
        for end in (1..=fixture.log.len()).rev() {
            let project = ProjectState::fold(&fixture.log[..end]).unwrap();
            let (short, more) = hierarchy(&project, false);
            let open: Vec<&TeamRow> = short.iter().filter(|r| !r.idle).collect();
            if !more || !open.iter().any(|r| r.depth >= 1) {
                continue;
            }
            let (all, _) = hierarchy(&project, true);
            assert!(short.len() < all.len());
            for row in &short {
                let parent = project.run(row.run).unwrap().run.parent;
                if let Some(parent) = parent {
                    assert!(short.iter().any(|r| r.run == parent), "{row:?}");
                }
            }
            for row in all.iter().filter(|r| project.run(r.run).unwrap().is_open()) {
                assert!(short.iter().any(|r| r.run == row.run), "{row:?}");
            }
            return;
        }
        panic!("fixture needs an open delegated run beside an ended one");
    }
}
