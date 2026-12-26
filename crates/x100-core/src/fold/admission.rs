use serde::{Deserialize, Serialize};

use super::project::ProjectState;
use super::records::RunRecord;
use crate::agent::AgentState;
use crate::id::{AgentId, RunId, TaskId};
use crate::job::{ProjectJob, ProjectRoutine, Schedule};
use crate::run::{Lease, LeaseState, RunPurpose};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotReusable {
    NoSuchRun,
    NotWork(RunPurpose),
    NoParent,
    NotYourChild,
    Retired,
    Failed,
    ContinuedBy { run: RunId },
    Open { run: RunId },
    OpenTask { task: TaskId },
    Working,
    OpenChild { run: RunId },
}

impl NotReusable {
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            NotReusable::Open { .. }
                | NotReusable::OpenTask { .. }
                | NotReusable::Working
                | NotReusable::OpenChild { .. }
        )
    }

    pub fn agent_busy(
        open_run: Option<RunId>,
        open_task: Option<TaskId>,
        working: bool,
    ) -> Option<NotReusable> {
        if let Some(run) = open_run {
            return Some(NotReusable::Open { run });
        }
        if let Some(task) = open_task {
            return Some(NotReusable::OpenTask { task });
        }
        working.then_some(NotReusable::Working)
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
            NotReusable::ContinuedBy { run } => {
                format!("it was continued by run {run}; reuse run {run}")
            }
            NotReusable::OpenTask { task } => format!(
                "its agent still holds task {task}, which waits for it with no run yet, and an \
                 agent works one assignment at a time"
            ),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverBound {
    Depth { limit: u32, depth: u32 },
    OpenChildren { limit: u32, open: usize },
}

impl OverBound {
    pub fn words(&self) -> String {
        match self {
            OverBound::Depth { limit, depth } => format!(
                "refused by `max_delegation_depth`, which is {limit}: a child of yours would be \
                 {depth} delegations below the project lead. Do this part yourself, or ask the \
                 builder to raise the setting"
            ),
            OverBound::OpenChildren { limit, open } => format!(
                "refused by `max_open_children`, which is {limit}: your run has {open} children \
                 open. `wait` for one to finish, then reuse it or delegate again"
            ),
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
        if let Some(run) = self.continued_by(target.run.id) {
            return Some(NotReusable::ContinuedBy { run });
        }
        let open_task = self
            .agents
            .get(&agent)
            .and_then(|a| a.open_tasks.first().copied());
        let busy = NotReusable::agent_busy(
            self.open_runs_of(agent)
                .find(|r| r.run.task.is_some())
                .map(|r| r.run.id),
            open_task,
            self.agent_leases_working(agent),
        );
        if busy.is_some() {
            return busy;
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

    pub fn work_children_in_flight(&self, run: RunId) -> impl Iterator<Item = RunId> + '_ {
        self.open_work_children(run).filter(|id| {
            self.runs
                .get(id)
                .and_then(|r| r.run.task)
                .and_then(|t| self.tasks.get(&t))
                .is_none_or(|t| !t.state.is_finished())
        })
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

    pub fn continued_by(&self, run: RunId) -> Option<RunId> {
        let agent = self.runs.get(&run)?.run.agent;
        let mut newest = None;
        let mut at = run;
        while let Some(next) = self
            .lineage
            .runs_of(agent)
            .iter()
            .filter_map(|id| self.runs.get(id))
            .find(|r| r.run.continues == Some(at) && r.run.id != run)
            .map(|r| r.run.id)
            .filter(|next| Some(*next) != newest)
        {
            newest = Some(next);
            at = next;
        }
        newest
    }

    pub fn warm_until(&self, lease: Lease) -> Option<Timestamp> {
        self.jobs
            .values()
            .filter(|j| j.job.does == ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease }))
            .filter_map(|j| match j.job.when {
                Schedule::Once { at } => Some(at),
                _ => None,
            })
            .max()
    }

    pub fn over_bounds(&self, parent: Option<RunId>) -> Option<OverBound> {
        let settings = &self.project.as_ref()?.settings;
        let depth = self.delegation_depth(parent) + 1;
        if depth > settings.max_delegation_depth {
            return Some(OverBound::Depth {
                limit: settings.max_delegation_depth,
                depth,
            });
        }
        let open = parent.map_or(0, |run| self.work_children_in_flight(run).count());
        (open >= settings.max_open_children as usize).then_some(OverBound::OpenChildren {
            limit: settings.max_open_children,
            open,
        })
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
