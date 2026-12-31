use std::collections::BTreeMap;

use super::project::{Project, ProjectState};
use super::records::{
    ActionRecord, AgentRecord, ChatEntry, FileRecord, JobRecord, LeaseRecord, MessageRecord,
    RunRecord, SkillRecord, Spent, TaskRecord,
};
use crate::action::{ActionState, Permit};
use crate::agent::AgentState;
use crate::comment::{Said, ThreadEntry};
use crate::event::Seq;
use crate::id::{ActionId, AgentId, FileId, JobId, MessageId, RunId, TaskId};
use crate::job::{JobState, ProjectJob};
use crate::message::Route;
use crate::money::{Money, Percent, Usage};

use crate::party::Party;
use crate::review::AgentsReview;
use crate::run::{Lease, LeaseGrant, LeaseStart, LeaseState, Run, RunPurpose};
use crate::task::{Assignment, TaskState};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Opened,
    Working,
    Waiting,
    Warm,
    Ended,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RunRow {
    pub run: Run,
    pub name: String,
    pub title: String,
    pub phase: RunPhase,
    pub lease: Option<LeaseGrant>,
    pub opened: Timestamp,
    pub active: Timestamp,
    pub ended: Option<Timestamp>,
    pub spent: Money,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_refused: Option<super::NotReusable>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetLine {
    pub spent: Money,
    pub budget: Money,
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentGroup {
    Lead,
    Others,
}

const LONG_PAUSES: usize = 2;

impl AgentGroup {
    pub const ALL: [AgentGroup; 2] = [AgentGroup::Lead, AgentGroup::Others];

    pub fn label(self) -> &'static str {
        match self {
            AgentGroup::Lead => "Project lead",
            AgentGroup::Others => "Other agents",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupCache {
    pub group: AgentGroup,
    pub usage: Usage,
    pub hit_rate: Option<Percent>,
    pub leases: u32,
    pub resumed: u32,
    pub turns: u32,
    pub warm_turns: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheSummary {
    pub hit_rate: Option<Percent>,
    pub turns: u32,
    pub warm_turns: u32,
    pub cold_starts: u32,
    pub resumed_starts: u32,
    pub by_group: [GroupCache; 2],
}

fn cache_hit_rate(u: &Usage) -> Option<Percent> {
    let total = u.all_input();
    if total == 0 {
        return None;
    }
    let pct = ((u128::from(u.cache_read) * 100) / u128::from(total)).min(100) as u8;
    Percent::new(pct).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetView {
    pub project: BudgetLine,
    pub agents: BTreeMap<AgentId, Spent>,
    pub usage: Usage,
    pub cache: CacheSummary,
}

impl ProjectState {
    pub fn seq(&self) -> Option<Seq> {
        self.seq
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    pub fn specs_on(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.settings.specs)
    }

    pub fn shown_specs<'a>(&self, task: &'a TaskRecord) -> &'a [crate::spec::SpecLink] {
        match self.specs_on() {
            true => &task.task.specs,
            false => &[],
        }
    }

    pub fn spent(&self) -> Money {
        self.spent
    }

    pub fn agents(&self) -> impl Iterator<Item = &AgentRecord> {
        self.agents.values()
    }

    pub fn agent(&self, id: AgentId) -> Option<&AgentRecord> {
        self.agents.get(&id)
    }

    pub fn agent_pick(&self, agent: AgentId) -> Option<&crate::message::ChatPick> {
        self.agent(agent)?.pick.as_ref()
    }

    pub fn leases(&self) -> impl Iterator<Item = &LeaseRecord> {
        self.leases.values()
    }

    pub fn lease(&self, id: Lease) -> Option<&LeaseRecord> {
        self.leases.get(&id)
    }

    pub fn runs(&self) -> impl Iterator<Item = &RunRecord> {
        self.runs.values()
    }

    pub fn run(&self, id: RunId) -> Option<&RunRecord> {
        self.runs.get(&id)
    }

    pub fn leases_of_run(&self, id: RunId) -> impl Iterator<Item = &LeaseRecord> {
        let first = Lease::first(id);
        self.leases
            .range(first..)
            .take_while(move |(l, _)| l.run == id)
            .map(|(_, r)| r)
    }

    pub fn open_run(&self, agent: AgentId, task: Option<TaskId>) -> Option<&RunRecord> {
        self.runs
            .values()
            .find(|r| r.is_open() && r.run.agent == agent && r.run.task == task)
    }

    pub fn review_opening(
        &self,
        task: TaskId,
        agent: AgentId,
        run: RunId,
    ) -> Option<(crate::agent::Agent, Run)> {
        let a = self.tasks.get(&task)?.state.assignment()?;
        let above = match a.delegator {
            crate::party::Party::Agent(delegator) => delegator,
            crate::party::Party::Builder
                if self.wants_final_review(task)
                    || self.in_final_review(task)
                    || self.reviewed_by_x100(task).is_some() =>
            {
                a.assignee
            }
            crate::party::Party::Builder => return None,
        };
        let parent = a
            .parent_run
            .or_else(|| self.latest_run(above).map(|r| r.run.id));
        let code = crate::task_search::number_of(self, task)
            .map_or_else(|| task.to_string(), crate::task::task_code);
        let reviewer = crate::agent::Agent {
            id: agent,
            name: format!("Review of {code}"),
        };
        let run = Run {
            id: run,
            agent,
            purpose: RunPurpose::Review,
            task: Some(task),
            parent,
            continues: None,
        };
        Some((reviewer, run))
    }

    pub fn wants_final_review(&self, task: TaskId) -> bool {
        let reviewed = self
            .reports_to_builder(task)
            .filter(|r| self.went_to_review(task, *r))
            .count();
        self.agents_review() == AgentsReview::EveryPart
            && self.reviewed_by_x100(task).is_none()
            && self.is_the_builders(task)
            && self.is_a_whole(task)
            && reviewed < self.agents_review().final_reviews()
    }

    pub fn wants_review_after(&self, task: TaskId) -> bool {
        let handed_on = self
            .tasks
            .get(&task)
            .and_then(|t| t.state.assignment())
            .is_some_and(|a| a.handed_from.is_some());
        self.agents_review() == AgentsReview::FinishedWork
            && self.reviewed_by_x100(task).is_none()
            && self.delegated_by_builder(task)
            && self.reflection_of(task).is_none()
            && (handed_on || self.is_a_whole(task))
            && !self.was_reviewed_as_finished(task)
            && !self.tasks.values().any(|t| t.reviews == Some(task))
    }

    pub fn every_part_in_since(&self, whole: TaskId) -> Option<Timestamp> {
        let TaskState::InProgress(held) = &self.tasks.get(&whole)?.state else {
            return None;
        };
        if !self.wants_review_after(whole) {
            return None;
        }
        let parts = self.parts_handed_out(whole, held.assignee);
        if !parts.iter().all(|t| t.state.is_finished()) {
            return None;
        }
        let since = parts.iter().filter_map(|t| t.done_at).max()?;
        let settled = parts
            .iter()
            .filter_map(|t| t.transitions.last())
            .map(|(seq, ..)| *seq)
            .max()?;
        (!self.builder_wrote_after(whole, settled)).then_some(since)
    }

    pub fn last_part_since(&self, part: TaskId) -> Option<Timestamp> {
        let last = self.tasks.get(&part)?;
        let whole = last.task.parent?;
        let (TaskState::InProgress(own), TaskState::InProgress(held)) =
            (&last.state, &self.tasks.get(&whole)?.state)
        else {
            return None;
        };
        if !self.wants_review_after(whole) || own.assignee == held.assignee {
            return None;
        }
        let others: Vec<_> = self
            .parts_handed_out(whole, held.assignee)
            .into_iter()
            .filter(|t| t.task.id != part)
            .collect();
        if !others.iter().all(|t| t.state.is_finished()) {
            return None;
        }
        others.iter().filter_map(|t| t.done_at).max()
    }

    fn parts_handed_out(&self, whole: TaskId, holder: AgentId) -> Vec<&TaskRecord> {
        self.subtasks(whole)
            .filter(|t| !self.is_a_landing_of(holder, t.task.id))
            .collect()
    }

    fn builder_wrote_after(&self, whole: TaskId, seq: Seq) -> bool {
        let said = self
            .messages
            .values()
            .any(|m| m.seq > seq && m.message.route == Route::BuilderToLead);
        let commented = self.tasks.get(&whole).is_some_and(|t| {
            t.thread
                .iter()
                .any(|e| e.seq > seq && e.comment().is_some_and(|c| c.by == Party::Builder))
        });
        said || commented
    }

    fn was_reviewed_as_finished(&self, task: TaskId) -> bool {
        self.tasks.get(&task).is_some_and(|t| {
            t.thread.iter().any(|e| {
                matches!(&e.said, Said::Report { report, .. }
                    if report.outcome == crate::task::Outcome::Completed)
                    && self.went_to_review(task, e.seq)
            })
        })
    }

    pub fn reviewed_by_x100(&self, task: TaskId) -> Option<TaskId> {
        self.tasks.get(&task)?.reviews
    }

    pub fn reviews_under_way(&self, lead: AgentId) -> impl Iterator<Item = &TaskRecord> {
        self.tasks.values().filter(move |t| {
            t.reviews.is_some()
                && matches!(&t.state, TaskState::InReview(a, ..) if a.assignee == lead)
        })
    }

    pub fn builder_wrote_since(&self, at: Timestamp) -> bool {
        self.messages
            .values()
            .any(|m| m.at > at && m.message.route == crate::message::Route::BuilderToLead)
    }

    fn delegated_by_builder(&self, task: TaskId) -> bool {
        self.tasks
            .get(&task)
            .and_then(|t| t.state.assignment())
            .is_some_and(|a| a.delegated_by(crate::party::Party::Builder))
    }

    pub fn is_a_whole(&self, task: TaskId) -> bool {
        self.delegated_by_builder(task)
            && self.reflection_of(task).is_none()
            && (self.reviewed_by_x100(task).is_some()
                || self.parts_done(task) >= self.agents_review().parts_of_a_whole())
    }

    pub fn agents_review(&self) -> AgentsReview {
        self.project()
            .map(|p| p.settings.review.agents)
            .unwrap_or_default()
    }

    pub fn lands_without_a_review_of_its_own(&self, task: TaskId) -> bool {
        self.agents_review() == AgentsReview::FinishedWork
            && self
                .root_of(task)
                .is_some_and(|root| self.delegated_by_builder(root))
    }

    pub fn is_a_landing_of(&self, agent: AgentId, task: TaskId) -> bool {
        self.tasks
            .get(&task)
            .and_then(|t| t.state.assignment())
            .is_some_and(|a| {
                a.assignee == agent && a.delegator == crate::party::Party::Agent(agent)
            })
    }

    fn root_of(&self, task: TaskId) -> Option<TaskId> {
        let mut at = task;
        while let Some(parent) = self.tasks.get(&at)?.task.parent {
            at = parent;
        }
        Some(at)
    }

    pub fn is_a_finished_whole(&self, task: TaskId) -> bool {
        self.is_a_whole(task)
            && self
                .tasks
                .get(&task)
                .and_then(|t| t.state.report())
                .is_some_and(|r| r.outcome == crate::task::Outcome::Completed)
    }

    pub fn owes_a_look(&self, reviewer: AgentId, task: TaskId) -> bool {
        self.is_a_finished_whole(task)
            && !self.tasks.get(&task).is_some_and(|t| {
                t.thread.iter().filter_map(|e| e.comment()).any(|c| {
                    c.by == crate::party::Party::Agent(reviewer) && c.in_reply_to.is_none()
                })
            })
    }

    fn parts_done(&self, task: TaskId) -> usize {
        self.subtasks(task)
            .filter(|t| matches!(t.state, TaskState::Done(..)))
            .map(|t| self.parts_done(t.task.id).max(1))
            .sum()
    }

    fn reports_of(&self, task: TaskId) -> impl Iterator<Item = Seq> {
        self.tasks
            .get(&task)
            .into_iter()
            .flat_map(|t| &t.thread)
            .filter(|e| matches!(e.said, Said::Report { .. }))
            .map(|e| e.seq)
    }

    fn reports_to_builder(&self, task: TaskId) -> impl Iterator<Item = Seq> {
        self.chat.iter().filter_map(move |e| match e.item {
            super::records::ChatItem::Report { task: t, .. } if t == task => Some(e.seq),
            _ => None,
        })
    }

    fn went_to_review(&self, task: TaskId, report: Seq) -> bool {
        let next = self.reports_of(task).find(|r| *r > report);
        self.review_runs_on(task)
            .any(|r| r.opened_at > report && next.is_none_or(|n| r.opened_at < n))
    }

    pub fn is_held_back(&self, entry: &super::records::ChatEntry) -> bool {
        match entry.item {
            super::records::ChatItem::Report { task, .. } => {
                let told = self.reviewed_by_x100(task).is_none()
                    && self.reports_to_builder(task).last() == Some(entry.seq)
                    && self
                        .tasks
                        .get(&task)
                        .is_some_and(|t| matches!(t.state, TaskState::Done(..)));
                self.is_the_builders(task) && !told && self.went_to_review(task, entry.seq)
            }
            super::records::ChatItem::Message(_) => false,
        }
    }

    pub fn was_reviewed_before(&self, task: TaskId) -> bool {
        self.review_runs_on(task).count() > self.reviews_of_latest_report(task)
    }

    pub fn in_final_review(&self, task: TaskId) -> bool {
        self.is_the_builders(task)
            && self
                .review_runs_on(task)
                .any(|r| r.is_open() && r.cannot_see.is_none())
    }

    pub fn awaits_repair(&self, task: TaskId) -> bool {
        let Some(t) = self.tasks.get(&task).filter(|t| t.sent_back.is_some()) else {
            return false;
        };
        let reported = t
            .thread
            .iter()
            .rev()
            .find(|e| matches!(e.said, Said::Report { .. }))
            .map(|e| e.seq);
        self.is_the_builders(task)
            && !self.runs.values().any(|r| {
                Some(r.opened_at) > reported && r.run.task.is_some_and(|c| t.children.contains(&c))
            })
    }

    pub fn is_the_builders(&self, task: TaskId) -> bool {
        self.tasks
            .get(&task)
            .and_then(|t| t.state.assignment())
            .is_some_and(|a| a.delegator == crate::party::Party::Builder)
    }

    pub fn review_run_on(&self, task: TaskId) -> Option<&RunRecord> {
        self.review_runs_on(task).max_by_key(|r| r.opened_at)
    }

    pub fn open_review_of(&self, task: TaskId) -> Option<&RunRecord> {
        self.review_runs_on(task).find(|r| r.is_open())
    }

    pub fn cannot_see_on(&self, task: TaskId) -> Option<(&RunRecord, &crate::fold::CannotSee)> {
        self.review_runs_on(task)
            .filter(|r| r.is_open())
            .find_map(|r| Some((r, r.cannot_see.as_ref()?)))
    }

    pub fn reviews_of_latest_report(&self, task: TaskId) -> usize {
        let reported = self.tasks.get(&task).and_then(|t| {
            t.thread
                .iter()
                .rev()
                .find(|e| matches!(e.said, Said::Report { .. }))
                .map(|e| e.seq)
        });
        self.review_runs_on(task)
            .filter(|r| Some(r.opened_at) > reported)
            .count()
    }

    fn review_runs_on(&self, task: TaskId) -> impl Iterator<Item = &RunRecord> {
        self.runs
            .values()
            .filter(move |r| r.run.purpose == RunPurpose::Review && r.run.task == Some(task))
    }

    pub fn review_run_of(&self, agent: AgentId) -> Option<&RunRecord> {
        self.latest_run(agent)
            .filter(|r| r.run.purpose == RunPurpose::Review)
    }

    pub fn purpose_of(&self, agent: AgentId, task: Option<TaskId>) -> RunPurpose {
        match self.open_run(agent, self.run_task(agent, task)) {
            Some(r) => r.run.purpose,
            None if self.is_lead(agent) && task.is_none() => RunPurpose::Lead,
            None => RunPurpose::Work,
        }
    }

    pub fn branch_run(&self, run: RunId, task: Option<TaskId>) -> Option<RunId> {
        task.map(|_| run)
            .or_else(|| self.runs.get(&run)?.run.branched())
    }

    pub fn run_task(&self, agent: AgentId, task: Option<TaskId>) -> Option<TaskId> {
        task.filter(|_| !self.is_lead(agent))
    }

    pub fn next_lease(&self, agent: AgentId, task: Option<TaskId>, fresh: RunId) -> Lease {
        let open = self.open_run(agent, self.run_task(agent, task));
        crate::run::next_lease(open.map(|r| (r.run.id, r.generations)), fresh)
    }

    pub fn starts_on_accept(&self, lease: Lease) -> Option<TaskId> {
        let d = self.leases.get(&lease)?;
        self.starting(d, d.task)
    }

    pub fn acting_now(&self, lease: Lease) -> Option<TaskId> {
        let d = self.leases.get(&lease)?;
        let current = self.current_task(d.run.agent).map(|t| t.task.id);
        crate::run::acts_for(d.run.task, current)
    }

    pub fn starts_on_given(&self, lease: Lease) -> Option<TaskId> {
        let d = self.leases.get(&lease)?;
        self.starting(d, self.acting_now(lease))
    }

    fn starting(&self, d: &LeaseRecord, task: Option<TaskId>) -> Option<TaskId> {
        let task = task.filter(|_| d.state == LeaseState::Running)?;
        matches!(&self.tasks.get(&task)?.state, TaskState::Pending(a) if a.assignee == d.run.agent)
            .then_some(task)
    }

    pub fn lease_is_live(&self, lease: Lease) -> bool {
        self.leases.get(&lease).is_some_and(|r| r.state.is_live())
    }

    pub fn live_lease_of(&self, run: RunId) -> Option<Lease> {
        self.runs
            .get(&run)?
            .latest()
            .filter(|l| self.lease_is_live(*l))
    }

    pub fn tasks(&self) -> impl Iterator<Item = &TaskRecord> {
        self.tasks.values()
    }

    pub fn task(&self, id: TaskId) -> Option<&TaskRecord> {
        self.tasks.get(&id)
    }

    pub fn messages(&self) -> impl Iterator<Item = &MessageRecord> {
        let mut sent: Vec<&MessageRecord> = self.messages.values().collect();
        sent.sort_by_key(|m| m.seq);
        sent.into_iter()
    }

    pub fn message(&self, id: MessageId) -> Option<&MessageRecord> {
        self.messages.get(&id)
    }

    pub fn chat(&self) -> &[ChatEntry] {
        &self.chat
    }

    pub fn jobs(&self) -> impl Iterator<Item = &JobRecord<ProjectJob>> {
        self.jobs.values()
    }

    pub fn job(&self, id: JobId) -> Option<&JobRecord<ProjectJob>> {
        self.jobs.get(&id)
    }

    pub fn actions(&self) -> impl Iterator<Item = &ActionRecord> {
        self.actions.values()
    }

    pub fn action(&self, id: ActionId) -> Option<&ActionRecord> {
        self.actions.get(&id)
    }

    pub fn unused_approvals(
        &self,
        agent: AgentId,
        permit: &Permit,
    ) -> impl Iterator<Item = ActionId> {
        self.gate.unused(agent, permit)
    }

    pub fn host_approved(&self, host: &str) -> bool {
        self.gate.is_familiar(host)
    }

    pub fn private_approved(&self, host: &str, private: &[std::net::IpAddr]) -> bool {
        self.gate.knows_private(host, private)
    }

    pub fn ever_assigned(&self, agent: AgentId) -> bool {
        self.gate.was_assigned(agent)
    }

    pub fn files(&self) -> impl Iterator<Item = &FileRecord> {
        self.files.values()
    }

    pub fn file_in_use(&self, id: FileId) -> bool {
        let said = |thread: &[ThreadEntry]| {
            thread.iter().any(|e| match &e.said {
                Said::Comment(c) => c.attachments.contains(&id),
                Said::Evidence { file, .. } => *file == id,
                _ => false,
            })
        };
        self.messages().any(|m| m.message.attachments.contains(&id))
            || self
                .tasks()
                .any(|t| t.task.attachments.contains(&id) || said(&t.thread))
            || self
                .files()
                .any(|f| said(&f.thread) || (f.file.id == id && !f.thread.is_empty()))
            || self.evidences().any(|e| e.item.file == Some(id))
            || self.file(id).is_some_and(|f| f.file.evidence.is_some())
    }

    pub fn file(&self, id: FileId) -> Option<&FileRecord> {
        self.files.get(&id)
    }

    pub fn skills(&self) -> &[SkillRecord] {
        &self.skills
    }

    pub fn acting_lease(&self, agent: AgentId) -> Option<Lease> {
        let a = self.agents.get(&agent)?;
        a.leases
            .iter()
            .rev()
            .copied()
            .find(|d| self.leases.get(d).is_some_and(|r| r.state.is_live()))
    }

    pub fn acting_leases(&self, agent: AgentId) -> Vec<Lease> {
        let Some(a) = self.agents.get(&agent) else {
            return Vec::new();
        };
        a.leases
            .iter()
            .copied()
            .filter(|d| self.leases.get(d).is_some_and(|r| r.state.is_live()))
            .collect()
    }

    pub fn acting_lease_for(&self, agent: AgentId, task: Option<TaskId>) -> Option<Lease> {
        let a = self.agents.get(&agent)?;
        a.leases.iter().rev().copied().find(|d| {
            self.leases
                .get(d)
                .is_some_and(|r| r.state.is_live() && task.is_none_or(|t| r.task == Some(t)))
        })
    }

    pub fn current_task(&self, agent: AgentId) -> Option<&TaskRecord> {
        let id = self.agents.get(&agent)?.open_tasks.last()?;
        self.tasks.get(id)
    }

    pub fn last_assignment(&self, agent: AgentId) -> Option<&Assignment> {
        let leases = &self.agents.get(&agent)?.leases;
        leases
            .iter()
            .rev()
            .filter_map(|lease| self.tasks.get(&self.leases.get(lease)?.task?))
            .filter_map(|task| task.state.assignment())
            .find(|a| a.assignee == agent)
    }

    pub fn image_assignment(
        &self,
        agent: AgentId,
        task: Option<TaskId>,
        purpose: RunPurpose,
    ) -> bool {
        if purpose != RunPurpose::Work {
            return false;
        }
        let task = match task {
            Some(id) => self.task(id),
            None => self.current_task(agent),
        };
        task.and_then(|t| t.state.assignment())
            .is_some_and(|a| a.assignee == agent && a.image_generation)
    }

    pub fn queue(&self, agent: AgentId) -> Vec<TaskId> {
        let Some(a) = self.agents.get(&agent) else {
            return Vec::new();
        };
        a.open_tasks
            .iter()
            .rev()
            .skip(1)
            .filter(|t| {
                self.tasks
                    .get(t)
                    .is_some_and(|r| matches!(r.state, TaskState::Pending(_)))
            })
            .copied()
            .collect()
    }

    pub fn queue_words(&self, agent: AgentId) -> Vec<String> {
        self.queue(agent)
            .into_iter()
            .filter_map(|t| self.tasks.get(&t))
            .map(|r| {
                let marks = r.marks();
                let marks = if marks.is_empty() {
                    String::new()
                } else {
                    format!(", {marks}")
                };
                format!(
                    "{} {} ({}){marks}",
                    crate::task::task_code(r.seq + 1),
                    r.task.id,
                    r.task.title
                )
            })
            .collect()
    }

    pub fn run_rows(&self) -> Vec<RunRow> {
        let mut records: Vec<&RunRecord> = self.runs.values().collect();
        records.sort_by_key(|r| r.opened_at);
        records.into_iter().map(|r| self.run_row(r)).collect()
    }

    fn run_row(&self, record: &RunRecord) -> RunRow {
        let leases: Vec<&LeaseRecord> = self.leases_of_run(record.run.id).collect();
        let latest = leases.last().copied();
        let active = leases
            .iter()
            .flat_map(|l| [Some(l.started), l.ended])
            .chain([Some(record.opened), record.closed])
            .flatten()
            .max()
            .unwrap_or(record.opened);
        RunRow {
            run: record.run.clone(),
            name: self
                .agents
                .get(&record.run.agent)
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            title: self.run_title(&record.run),
            phase: self.run_phase(record, latest),
            lease: latest.map(|l| l.grant.clone()),
            opened: record.opened,
            active,
            ended: record.closed,
            spent: leases.iter().fold(Money::ZERO, |sum, l| sum + l.spent.cost),
            reuse_refused: self.reuse_by_parent(record.run.id),
        }
    }

    fn run_title(&self, run: &Run) -> String {
        let task = run.task.and_then(|t| self.tasks.get(&t));
        if let Some(task) = task {
            return task.task.title.clone();
        }
        self.project
            .as_ref()
            .map(|p| p.identity.name.clone())
            .unwrap_or_default()
    }

    pub fn phase_of_run(&self, run: RunId) -> Option<RunPhase> {
        let record = self.runs.get(&run)?;
        let latest = self.leases_of_run(run).last();
        Some(self.run_phase(record, latest))
    }

    fn run_phase(&self, record: &RunRecord, latest: Option<&LeaseRecord>) -> RunPhase {
        let failed = latest.is_some_and(|l| matches!(l.state, LeaseState::Failed(_)));
        if !record.is_open() {
            return if failed {
                RunPhase::Failed
            } else {
                RunPhase::Ended
            };
        }
        match latest.map(|l| &l.state) {
            Some(LeaseState::Warm) => return RunPhase::Warm,
            Some(state) if state.is_live() => return RunPhase::Working,
            _ => {}
        }
        let waiting = self
            .agents
            .get(&record.run.agent)
            .is_some_and(|a| matches!(a.state, AgentState::Waiting(_)));
        match (waiting, failed) {
            (true, _) => RunPhase::Waiting,
            (false, true) => RunPhase::Failed,
            (false, false) => RunPhase::Opened,
        }
    }

    pub fn is_lead(&self, agent: AgentId) -> bool {
        self.project.as_ref().is_some_and(|p| p.lead == agent)
    }

    pub fn name_of(&self, agent: AgentId) -> String {
        self.agent(agent)
            .map_or_else(|| "an agent".into(), |a| a.name.clone())
    }

    pub fn latest_run(&self, agent: AgentId) -> Option<&RunRecord> {
        self.newest_run(agent, |_| true)
    }

    pub(crate) fn newest_run(
        &self,
        agent: AgentId,
        keep: impl Fn(&RunRecord) -> bool,
    ) -> Option<&RunRecord> {
        self.lineage
            .runs_of(agent)
            .iter()
            .filter_map(|id| self.runs.get(id))
            .filter(|r| keep(r))
            .max_by_key(|r| (r.is_open(), r.opened_at))
    }

    pub fn parent_of(&self, agent: AgentId) -> Option<AgentId> {
        let lead = self.project.as_ref()?.lead;
        if agent == lead {
            return None;
        }
        let parent = self
            .parent_run_of(agent)
            .and_then(|p| self.runs.get(&p))
            .map(|p| p.run.agent);
        Some(parent.unwrap_or(lead))
    }

    pub fn parent_run_of(&self, agent: AgentId) -> Option<RunId> {
        self.newest_run(agent, |r| r.run.parent.is_some())
            .and_then(|r| r.run.parent)
    }

    pub fn descends_from(&self, agent: AgentId, ancestor: AgentId) -> bool {
        self.trail(agent).contains(&ancestor)
    }

    pub fn children(&self, agent: AgentId) -> Vec<AgentId> {
        let delegated = self
            .lineage
            .runs_of(agent)
            .iter()
            .flat_map(|run| self.lineage.children_of(*run))
            .filter_map(|child| self.runs.get(child))
            .map(|child| child.run.agent);
        let lead = self.is_lead(agent);
        let unparented = self
            .agents
            .keys()
            .copied()
            .filter(move |_| lead)
            .filter(|a| self.parent_run_of(*a).is_none());
        delegated
            .chain(unparented)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|a| *a != agent && self.parent_of(*a) == Some(agent))
            .filter(|a| {
                self.agents
                    .get(a)
                    .is_some_and(|r| r.state != AgentState::Retired)
            })
            .collect()
    }

    pub fn delegates(&self, agent: AgentId) -> bool {
        self.is_lead(agent)
            || self.lineage.runs_of(agent).iter().any(|run| {
                self.runs.get(run).is_some_and(RunRecord::is_open) && self.has_delegated(*run)
            })
    }

    pub fn counts_long_pause(&self, since: Timestamp) -> bool {
        self.long_pauses.len() < LONG_PAUSES
            && self.long_pauses.last().is_none_or(|last| since >= *last)
    }

    pub fn long_cache(&self, agent: AgentId) -> bool {
        self.long_pauses.len() >= LONG_PAUSES || self.delegates(agent)
    }

    pub fn retires_at(
        &self,
        agent: AgentId,
        after: std::time::Duration,
        runs: u32,
    ) -> Option<crate::time::Timestamp> {
        let a = self.agents.get(&agent)?;
        if self.is_lead(agent)
            || !matches!(a.state, AgentState::Idle | AgentState::Planned)
            || !a.open_tasks.is_empty()
            || self.merging_into(agent).is_some()
        {
            return None;
        }
        let mine: Vec<&RunRecord> = self
            .lineage
            .runs_of(agent)
            .iter()
            .filter_map(|run| self.runs.get(run))
            .collect();
        if mine.iter().any(|r| r.is_open() && r.run.task.is_some()) {
            return None;
        }
        let quiet = mine
            .iter()
            .filter_map(|r| r.closed)
            .chain(a.leases.iter().filter_map(|l| self.leases.get(l)?.ended))
            .fold(a.joined, std::cmp::Ord::max);
        match mine.len() as u64 >= u64::from(runs) {
            true => Some(quiet),
            false => Some(quiet + after),
        }
    }

    pub fn is_settling(&self) -> bool {
        self.leases().any(|d| {
            matches!(
                d.state,
                LeaseState::Starting | LeaseState::Running | LeaseState::Compacting
            ) || (d.state.is_live() && self.run(d.lease.run).is_some_and(|r| !r.is_open()))
        })
    }

    pub fn holds_live_lease(&self, agent: AgentId) -> bool {
        self.agents
            .get(&agent)
            .is_some_and(|a| a.leases.iter().any(|l| self.lease_is_live(*l)))
    }

    pub fn merging_into(&self, agent: AgentId) -> Option<TaskId> {
        self.tasks.values().find_map(|t| match &t.state {
            crate::task::TaskState::InReview(a, ..)
                if t.state.approved() && a.delegator == crate::party::Party::Agent(agent) =>
            {
                Some(t.task.id)
            }
            _ => None,
        })
    }

    pub fn has_delegated(&self, run: RunId) -> bool {
        !self.lineage.children_of(run).is_empty()
    }

    pub fn trail(&self, agent: AgentId) -> Vec<AgentId> {
        let mut trail = vec![agent];
        while let Some(parent) = trail.last().and_then(|a| self.parent_of(*a)) {
            if trail.contains(&parent) {
                break;
            }
            trail.push(parent);
        }
        trail.reverse();
        trail
    }

    pub fn live_leases(&self) -> impl Iterator<Item = &LeaseRecord> {
        self.leases.values().filter(|d| d.state.is_live())
    }

    pub fn jobs_of(&self, agent: AgentId) -> impl Iterator<Item = &JobRecord<ProjectJob>> {
        self.jobs.values().filter(move |j| {
            matches!(j.state, JobState::Scheduled { .. })
                && match &j.job.does {
                    ProjectJob::Wake { scheduled_by, .. }
                    | ProjectJob::Delegate { scheduled_by, .. } => *scheduled_by == agent,
                    ProjectJob::Routine(_) => false,
                }
        })
    }

    pub fn task_is_live(&self, task: TaskId) -> bool {
        match self.tasks.get(&task).and_then(|t| t.state.worked_by()) {
            Some(agent) => self.assignee_on(task) && self.at_work(agent),
            None => false,
        }
    }

    pub fn task_on(&self, task: TaskId) -> bool {
        let Some(rec) = self.tasks.get(&task) else {
            return false;
        };
        rec.state.worked_by().is_some()
            && (self.assignee_on(task) || rec.children.iter().any(|c| self.task_on(*c)))
    }

    pub(crate) fn assignee_on(&self, task: TaskId) -> bool {
        use crate::agent::Waiting;
        use crate::run::{RoomWait, acts_for};
        let Some(assignee) = self.tasks.get(&task).and_then(|t| t.state.worked_by()) else {
            return false;
        };
        let Some(agent) = self.agents.get(&assignee) else {
            return false;
        };
        if self.stop_holding(agent.id).is_some() {
            return false;
        }
        let current = agent.open_tasks.last().copied();
        let drives = || {
            agent.leases.iter().any(|d| {
                self.leases.get(d).is_some_and(|r| {
                    r.state.is_live() && acts_for(r.run.task, current) == Some(task)
                })
            })
        };
        match &agent.state {
            AgentState::Working => drives(),
            AgentState::Waiting(Waiting::OnWaits) => current == Some(task) || drives(),
            AgentState::Waiting(Waiting::ForRoom(why)) => {
                current == Some(task)
                    && matches!(RoomWait::of(why), RoomWait::Queued { .. })
                    && !self.room_wait_overdue.contains_key(&agent.id)
            }
            AgentState::Planned | AgentState::Idle | AgentState::Retired => false,
        }
    }

    fn at_work(&self, agent: AgentId) -> bool {
        let working = self
            .agents
            .get(&agent)
            .is_some_and(|r| r.state == AgentState::Working);
        let running = || {
            self.acting_lease(agent)
                .and_then(|d| self.leases.get(&d))
                .is_some_and(|d| d.state == crate::run::LeaseState::Running)
        };
        working && self.stop_holding(agent).is_none() && (!self.is_paused() || running())
    }

    pub fn open_questions(&self) -> impl Iterator<Item = &MessageRecord> {
        self.chat
            .iter()
            .filter_map(|e| match e.item {
                super::records::ChatItem::Message(id) => self.messages.get(&id),
                super::records::ChatItem::Report { .. } => None,
            })
            .filter(|m| m.message.is_builder_question() && m.reply.is_none())
    }

    pub fn held_actions(&self) -> impl Iterator<Item = &ActionRecord> {
        self.actions
            .values()
            .filter(|a| a.state == ActionState::Held)
    }

    pub fn is_live(&self) -> bool {
        self.agents.keys().any(|a| self.at_work(*a))
    }

    pub fn agent_count(&self) -> usize {
        self.agents
            .values()
            .filter(|a| a.state != AgentState::Retired)
            .count()
    }

    pub fn budget(&self) -> Option<BudgetView> {
        let project = self.project.as_ref()?;
        let budget = project.settings.budget;
        Some(BudgetView {
            project: BudgetLine {
                spent: self.spent,
                budget,
                stopped: crate::ledger::admits(budget, self.spent).is_err(),
            },
            agents: self.agents.values().map(|a| (a.id, a.spent)).collect(),
            usage: self.usage,
            cache: self.cache_summary(project.lead),
        })
    }

    pub fn input_tokens(&self, agent: Option<AgentId>) -> u64 {
        match agent {
            None => self.usage.all_input(),
            Some(agent) => self
                .leases
                .values()
                .filter(|rec| rec.run.agent == agent)
                .map(|rec| rec.spent.usage.all_input())
                .fold(0, u64::saturating_add),
        }
    }

    fn cache_summary(&self, lead: AgentId) -> CacheSummary {
        let mut by_group = AgentGroup::ALL.map(|group| GroupCache {
            group,
            usage: Usage::default(),
            hit_rate: None,
            leases: 0,
            resumed: 0,
            turns: 0,
            warm_turns: 0,
        });
        let mut turns = 0u32;
        let mut warm_turns = 0u32;
        let mut cold_starts = 0u32;
        let mut resumed_starts = 0u32;

        for rec in self.leases.values() {
            let idx = usize::from(rec.run.agent != lead);
            let bucket = &mut by_group[idx];
            bucket.usage += rec.spent.usage;
            bucket.leases = bucket.leases.saturating_add(1);
            let is_resumed = matches!(rec.grant.why, LeaseStart::Resumed { .. });
            if is_resumed {
                bucket.resumed = bucket.resumed.saturating_add(1);
                resumed_starts = resumed_starts.saturating_add(1);
            } else {
                cold_starts = cold_starts.saturating_add(1);
            }
            let warm = rec.turns.saturating_sub(1);
            bucket.turns = bucket.turns.saturating_add(rec.turns);
            bucket.warm_turns = bucket.warm_turns.saturating_add(warm);
            turns = turns.saturating_add(rec.turns);
            warm_turns = warm_turns.saturating_add(warm);
        }
        for bucket in &mut by_group {
            bucket.hit_rate = cache_hit_rate(&bucket.usage);
        }
        CacheSummary {
            hit_rate: cache_hit_rate(&self.usage),
            turns,
            warm_turns,
            cold_starts,
            resumed_starts,
            by_group,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_role_group_says_the_retired_title() {
        for group in AgentGroup::ALL {
            assert!(
                !group
                    .label()
                    .to_lowercase()
                    .contains(crate::testing::RETIRED_TITLE)
            );
        }
        assert_eq!(AgentGroup::Lead.label(), "Project lead");
        assert_eq!(AgentGroup::Others.label(), "Other agents");
    }
    use crate::effort::Effort;
    use crate::event::{Envelope, ProjectEvent, Seq};
    use crate::harness::ModelName;
    use crate::id::{HarnessId, MachineId};
    use crate::ledger::{Charge, ChargeSource, CostBasis};
    use crate::party::Actor;
    use crate::run::{LeaseEvent, LeaseGrant, RetireReason, RunEvent, View};
    use crate::testing::fernleaf;

    #[test]
    fn budget_cache_summary_tracks_hit_rate_warm_turns_resumed_starts_and_the_lead_apart() {
        let f = fernleaf();
        let mut s = ProjectState::fold(&f.log).expect("fernleaf folds");
        let mut seq = s.seq().unwrap().0;
        let at = f.log.last().unwrap().at;
        let live: Vec<Lease> = s
            .leases()
            .filter(|d| d.state.is_live())
            .map(|d| d.lease)
            .collect();
        let next_of = |agent| {
            let run = s
                .runs()
                .find(|r| r.is_open() && r.run.agent == agent)
                .expect("an open run");
            Lease {
                run: run.run.id,
                generation: run.generations + 1,
            }
        };
        let d_lead_1 = next_of(f.lead);
        let d_lead_2 = d_lead_1.next();
        let d_tech = next_of(f.tech);
        let mut push = |event: ProjectEvent| {
            seq += 1;
            s.apply(&Envelope {
                seq: Seq(seq),
                at,
                by: Actor::Daemon,
                event,
            })
            .unwrap();
        };
        for id in live {
            push(ProjectEvent::Lease {
                lease: id,
                event: LeaseEvent::Retired(RetireReason::WarmTooLong),
            });
        }

        let mk = |lease: Lease, why| ProjectEvent::Run {
            run: lease.run,
            event: RunEvent::LeaseGranted {
                generation: lease.generation,
                grant: LeaseGrant {
                    harness: HarnessId::from_u128(1),
                    model: ModelName("m".into()),
                    effort: Effort::Medium,
                    machine: MachineId::from_u128(1),
                    view: View::Headless,
                    why,
                    chosen: Default::default(),
                },
            },
        };
        push(mk(d_lead_1, LeaseStart::Wake));
        push(ProjectEvent::Lease {
            lease: d_lead_1,
            event: LeaseEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Lease {
            lease: d_lead_1,
            event: LeaseEvent::TurnEnded,
        });
        push(ProjectEvent::Lease {
            lease: d_lead_1,
            event: LeaseEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Lease {
            lease: d_lead_1,
            event: LeaseEvent::TurnEnded,
        });
        push(ProjectEvent::Charged(Charge {
            source: ChargeSource::Turn {
                lease: d_lead_1,
                agent: f.lead,
            },
            usage: Usage {
                input: 100,
                output: 20,
                cache_read: 900,
                cache_write_short: 0,
                cache_write_long: 0,
            },
            cost: Money::from_micros(100),
            basis: CostBasis::Reported,
        }));
        push(ProjectEvent::Lease {
            lease: d_lead_1,
            event: LeaseEvent::Retired(RetireReason::SlotNeeded),
        });
        push(mk(d_lead_2, LeaseStart::Resumed { from: d_lead_1 }));
        push(ProjectEvent::Lease {
            lease: d_lead_2,
            event: LeaseEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Lease {
            lease: d_lead_2,
            event: LeaseEvent::TurnEnded,
        });
        push(mk(d_tech, LeaseStart::Wake));
        push(ProjectEvent::Lease {
            lease: d_tech,
            event: LeaseEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Lease {
            lease: d_tech,
            event: LeaseEvent::TurnEnded,
        });
        push(ProjectEvent::Charged(Charge {
            source: ChargeSource::Turn {
                lease: d_tech,
                agent: f.tech,
            },
            usage: Usage {
                input: 500,
                output: 50,
                cache_read: 500,
                cache_write_short: 0,
                cache_write_long: 0,
            },
            cost: Money::from_micros(100),
            basis: CostBasis::Reported,
        }));

        let cache = s.budget().unwrap().cache;
        assert_eq!(cache.resumed_starts, 1);
        assert!(cache.cold_starts >= 2);
        let project_lead = &cache.by_group[0];
        assert_eq!(project_lead.group, AgentGroup::Lead);
        assert_eq!(project_lead.resumed, 1);
        assert!(project_lead.warm_turns >= 1);
        assert!(project_lead.hit_rate.is_some());
        let others = &cache.by_group[1];
        assert_eq!(others.group, AgentGroup::Others);
        assert!(others.leases >= 1);
        assert!(others.hit_rate.is_some());
    }

    #[test]
    fn long_pauses_that_overlap_count_once_and_two_are_enough() {
        let at = super::Timestamp::from_millis;
        let mut s = super::ProjectState::default();
        assert!(s.counts_long_pause(at(0)));
        s.long_pauses.push(at(400));
        assert!(
            !s.counts_long_pause(at(10)),
            "it began before the last ended"
        );
        assert!(s.counts_long_pause(at(400)));
        s.long_pauses.push(at(900));
        assert!(!s.counts_long_pause(at(1_000)), "the project has switched");
    }
}
