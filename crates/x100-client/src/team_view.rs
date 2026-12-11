use std::collections::{BTreeMap, BTreeSet};

use x100_core::fold::{ProjectState, RunPhase, RunRow};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::run::{Run, RunPurpose};
use x100_core::thread::ThreadKey;

pub const RUN_STACK_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunNode {
    pub agent: AgentId,
    pub run: RunId,
    pub name: String,
    pub label: String,
    pub task: Option<TaskId>,
    pub phase: RunPhase,
    pub depth: usize,
    pub children: usize,
    pub collapsed: bool,
    pub idle: bool,
    pub continues: Option<RunId>,
}

impl RunNode {
    pub fn key(&self) -> ThreadKey {
        ThreadKey::run(self.agent, self.run)
    }
}

pub fn tree(project: &ProjectState, collapsed: &BTreeSet<RunId>) -> Vec<RunNode> {
    let runs = project.run_rows();
    let known: BTreeSet<RunId> = runs.iter().map(|r| r.run.id).collect();
    let parent = |r: &RunRow| r.run.parent.filter(|p| known.contains(p));
    let mut children: BTreeMap<Option<RunId>, Vec<&RunRow>> = BTreeMap::new();
    for r in &runs {
        children.entry(parent(r)).or_default().push(r);
    }
    let mut roots = children.get(&None).cloned().unwrap_or_default();
    roots.sort_by_key(|r| !project.is_lead(r.run.agent));
    let mut out = Vec::new();
    let mut pending: Vec<(&RunRow, usize)> = roots.into_iter().rev().map(|r| (r, 0)).collect();
    while let Some((r, depth)) = pending.pop() {
        let below = children.get(&Some(r.run.id)).cloned().unwrap_or_default();
        let shut = collapsed.contains(&r.run.id) && !below.is_empty();
        out.push(node(project, r, depth, below.len(), shut));
        if !shut {
            pending.extend(below.into_iter().rev().map(|c| (c, depth + 1)));
        }
    }
    out
}

fn node(project: &ProjectState, r: &RunRow, depth: usize, children: usize, shut: bool) -> RunNode {
    RunNode {
        agent: r.run.agent,
        run: r.run.id,
        name: r.name.clone(),
        label: label(project, &r.run, &r.title),
        task: r.run.task,
        phase: r.phase,
        depth,
        children,
        collapsed: shut,
        idle: !matches!(
            r.phase,
            RunPhase::Opened | RunPhase::Working | RunPhase::Waiting
        ),
        continues: r.run.continues,
    }
}

pub fn label(project: &ProjectState, run: &Run, title: &str) -> String {
    let task = run.task.filter(|t| project.task(*t).is_some());
    match (run.purpose, task) {
        (RunPurpose::Review, Some(task)) => {
            let code = crate::roadmap::task_numbers(project)
                .get(&task)
                .map_or_else(|| task.to_string(), |n| crate::roadmap::task_code(*n));
            format!("Review of {code}")
        }
        (_, None) if project.is_lead(run.agent) => "Lead".into(),
        _ => title.to_owned(),
    }
}

pub fn run_label(project: &ProjectState, run: RunId) -> Option<String> {
    project
        .run_rows()
        .into_iter()
        .find(|r| r.run.id == run)
        .map(|r| label(project, &r.run, &r.title))
}

pub fn builds(
    project: &ProjectState,
    cap: x100_core::capacity::ByteCount,
    node: &RunNode,
) -> Option<String> {
    crate::words::builds(project.agent(node.agent)?.build_output.as_ref(), cap)
}

pub fn phase_word(phase: RunPhase) -> &'static str {
    match phase {
        RunPhase::Opened => "opened",
        RunPhase::Working => "working",
        RunPhase::Waiting => "waiting",
        RunPhase::Warm => "warm",
        RunPhase::Ended => "ended",
        RunPhase::Failed => "failed",
    }
}

pub fn run_of(project: &ProjectState, token: &str) -> Option<ThreadKey> {
    if let Ok(run) = token.parse::<RunId>() {
        let record = project.run(run)?;
        return Some(ThreadKey::run(record.run.agent, run));
    }
    let agent = token.parse::<AgentId>().ok()?;
    let record = project.latest_run(agent)?;
    Some(ThreadKey::run(agent, record.run.id))
}

pub fn runs_named(project: &ProjectState, text: &str) -> Vec<ThreadKey> {
    let mut found: Vec<ThreadKey> = Vec::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if let Some(key) = run_of(project, word).filter(|k| !found.contains(k)) {
            found.push(key);
        }
    }
    found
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
    fn the_tree_starts_at_the_lead_and_nests_each_run_under_the_run_that_delegated_it() {
        let fixture = x100_core::testing::fernleaf();
        let project = ProjectState::fold(&fixture.log).unwrap();
        let all = tree(&project, &BTreeSet::new());
        assert_eq!(all.len(), project.run_rows().len());
        assert!(project.is_lead(all[0].agent), "{all:#?}");
        assert_eq!(all[0].label, "Lead");
        assert!(all.iter().any(|r| r.depth >= 2), "{all:#?}");
        for row in &all {
            assert_eq!(row.depth, depth_by_parents(&project, row.run), "{row:?}");
            let run = &project.run(row.run).unwrap().run;
            if let Some(task) = run.task
                && run.purpose == RunPurpose::Work
            {
                assert_eq!(row.label, project.task(task).unwrap().task.title);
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
    fn a_collapsed_run_hides_every_run_below_it_and_keeps_its_own_row() {
        let fixture = x100_core::testing::fernleaf();
        let project = ProjectState::fold(&fixture.log).unwrap();
        let all = tree(&project, &BTreeSet::new());
        let mid = all
            .iter()
            .find(|r| r.depth == 1 && r.children > 0)
            .expect("a delegated run that delegated");
        let shut = tree(&project, &BTreeSet::from([mid.run]));
        let at = shut.iter().position(|r| r.run == mid.run).unwrap();
        assert!(shut[at].collapsed);
        assert!(shut.len() < all.len());
        let next = shut.get(at + 1);
        assert!(next.is_none_or(|n| n.depth <= mid.depth), "{next:?}");
        let leaf = all.iter().find(|r| r.children == 0).unwrap();
        let same = tree(&project, &BTreeSet::from([leaf.run]));
        assert_eq!(same.len(), all.len());
        assert!(same.iter().all(|r| !r.collapsed));
    }

    #[test]
    fn a_review_run_is_named_for_the_task_it_reviews() {
        let fixture = x100_core::testing::fernleaf();
        let project = ProjectState::fold(&fixture.log).unwrap();
        let task = fixture.site;
        let run = Run {
            id: RunId::from_u128(7),
            agent: fixture.tech,
            purpose: RunPurpose::Review,
            task: Some(task),
            parent: None,
            continues: None,
        };
        let n = crate::roadmap::task_numbers(&project)[&task];
        assert_eq!(
            label(&project, &run, "ignored"),
            format!("Review of {}", crate::roadmap::task_code(n))
        );
    }

    #[test]
    fn an_agent_or_a_run_named_in_text_is_the_run_it_opens() {
        let fixture = x100_core::testing::fernleaf();
        let project = ProjectState::fold(&fixture.log).unwrap();
        let rows = project.run_rows();
        let some = rows.last().unwrap();
        let latest = project.latest_run(fixture.tech).unwrap().run.id;
        let text = format!(
            "{} said so on {}, and again on {}.",
            fixture.tech, some.run.id, some.run.id
        );
        assert_eq!(
            runs_named(&project, &text),
            vec![
                ThreadKey::run(fixture.tech, latest),
                ThreadKey::run(some.run.agent, some.run.id)
            ]
        );
        assert!(runs_named(&project, "run_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z").is_empty());
    }
}
