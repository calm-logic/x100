use serde::{Deserialize, Serialize};

use super::project::ProjectState;
use super::records::RunRecord;
use crate::agent::AgentState;
use crate::id::{AgentId, RunId};
use crate::run::{LeaseState, RunPurpose};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotReusable {
    NoSuchRun,
    NotWork(RunPurpose),
    NoParent,
    NotYourChild,
    Retired,
    Failed,
    Open { run: RunId },
    Working,
    OpenChild { run: RunId },
}

impl NotReusable {
    pub fn passes(&self) -> bool {
        matches!(
            self,
            NotReusable::Open { .. } | NotReusable::Working | NotReusable::OpenChild { .. }
        )
    }

    pub fn words(&self) -> String {
        match self {
            NotReusable::NoSuchRun => "there is no such run".into(),
            NotReusable::NotWork(RunPurpose::Review) => {
                "it is a review run, and a review is never reused".into()
            }
            NotReusable::NotWork(_) => "it is the project lead's own run".into(),
            NotReusable::NoParent => "no run delegated it".into(),
            NotReusable::NotYourChild => {
                "no run of yours delegated it: you reuse only your own children".into()
            }
            NotReusable::Retired => "its agent has retired".into(),
            NotReusable::Failed => "it failed".into(),
            NotReusable::Open { run } => {
                format!(
                    "its agent still has run {run} open, and an agent works one assignment at a time"
                )
            }
            NotReusable::Working => "its agent's connection is still working".into(),
            NotReusable::OpenChild { run } => format!("its child run {run} is still open"),
        }
    }
}

impl ProjectState {
    pub fn reuse_refused(&self, by: AgentId, run: RunId) -> Option<NotReusable> {
        let Some(target) = self.runs.get(&run) else {
            return Some(NotReusable::NoSuchRun);
        };
        let parent = target.run.parent.and_then(|p| self.runs.get(&p));
        if parent.is_none_or(|p| p.run.agent != by) {
            return Some(NotReusable::NotYourChild);
        }
        self.reuse_state(target)
    }

    pub fn reuse_by_parent(&self, run: RunId) -> Option<NotReusable> {
        let Some(target) = self.runs.get(&run) else {
            return Some(NotReusable::NoSuchRun);
        };
        match target.run.parent.and_then(|p| self.runs.get(&p)) {
            Some(parent) => self.reuse_refused(parent.run.agent, run),
            None if target.run.purpose != RunPurpose::Work => {
                Some(NotReusable::NotWork(target.run.purpose))
            }
            None => Some(NotReusable::NoParent),
        }
    }

    fn reuse_state(&self, target: &RunRecord) -> Option<NotReusable> {
        if target.run.purpose != RunPurpose::Work {
            return Some(NotReusable::NotWork(target.run.purpose));
        }
        let agent = target.run.agent;
        if self
            .agents
            .get(&agent)
            .is_none_or(|a| a.state == AgentState::Retired)
        {
            return Some(NotReusable::Retired);
        }
        if self.run_failed(target) {
            return Some(NotReusable::Failed);
        }
        if let Some(open) = self.open_runs_of(agent).next() {
            return Some(NotReusable::Open { run: open.run.id });
        }
        if self.agent_leases_working(agent) {
            return Some(NotReusable::Working);
        }
        self.open_work_children(target.run.id)
            .next()
            .map(|child| NotReusable::OpenChild { run: child })
    }

    pub fn run_failed(&self, run: &RunRecord) -> bool {
        run.latest()
            .and_then(|l| self.leases.get(&l))
            .is_some_and(|l| matches!(l.state, LeaseState::Failed(_)))
    }

    fn open_runs_of(&self, agent: AgentId) -> impl Iterator<Item = &RunRecord> {
        self.lineage
            .runs_of(agent)
            .iter()
            .filter_map(|id| self.runs.get(id))
            .filter(|r| r.is_open())
    }

    fn agent_leases_working(&self, agent: AgentId) -> bool {
        self.agents.get(&agent).is_some_and(|a| {
            a.leases.iter().any(|l| {
                self.leases
                    .get(l)
                    .is_some_and(|r| r.state.is_live() && r.state != LeaseState::Warm)
            })
        })
    }

    pub fn open_work_children(&self, run: RunId) -> impl Iterator<Item = RunId> + '_ {
        self.lineage
            .children_of(run)
            .iter()
            .filter_map(|id| self.runs.get(id))
            .filter(|r| r.is_open() && r.run.purpose == RunPurpose::Work)
            .map(|r| r.run.id)
    }

    pub fn delegation_depth(&self, run: Option<RunId>) -> u32 {
        let lead = self.project.as_ref().map(|p| p.lead);
        let mut depth = 0;
        let mut seen = Vec::new();
        let mut at = run.and_then(|id| self.runs.get(&id));
        while let Some(r) = at.filter(|r| !seen.contains(&r.run.id)) {
            seen.push(r.run.id);
            if r.run.purpose == RunPurpose::Work && Some(r.run.agent) != lead {
                depth += 1;
            }
            at = r.run.parent.and_then(|p| self.runs.get(&p));
        }
        depth
    }

    pub fn child_runs_of_agent(&self, agent: AgentId) -> Vec<&RunRecord> {
        let mut children: Vec<&RunRecord> = self
            .lineage
            .runs_of(agent)
            .iter()
            .flat_map(|run| self.lineage.children_of(*run))
            .filter_map(|id| self.runs.get(id))
            .filter(|r| r.run.agent != agent)
            .collect();
        children.sort_by_key(|r| std::cmp::Reverse(r.opened_at));
        children
    }

    pub fn continued_runs(&self, run: RunId) -> Vec<RunId> {
        let mut out = Vec::new();
        let mut at = self.runs.get(&run).and_then(|r| r.run.continues);
        while let Some(id) = at.filter(|id| !out.contains(id) && *id != run) {
            out.push(id);
            at = self.runs.get(&id).and_then(|r| r.run.continues);
        }
        out
    }
}
