//! What each tab and view reads from a project's state.

use std::collections::BTreeMap;

use super::project::{Project, ProjectState};
use super::records::{
    ActionRecord, AgentRecord, ChatEntry, DriverRecord, FileRecord, JobRecord, MessageRecord,
    SkillRecord, SpecRecord, Spent, TaskRecord, TrialRecord,
};
use crate::action::{ActionState, Permit};
use crate::agent::{AgentState, Position};
use crate::driver::{Purpose, StartReason};
use crate::effort::EffortRange;
use crate::event::Seq;
use crate::id::{ActionId, AgentId, DriverId, FileId, JobId, MessageId, TaskId, TrialId};
use crate::job::{JobState, ProjectJob};
use crate::ledger::{Budgets, Payer};
use crate::memory::SkillScope;
use crate::message::Route;
use crate::money::{Money, Percent, Usage};
use crate::party::Party;
use crate::spec::SpecKind;
use crate::task::{ReviewState, TaskState};
use crate::trial::TrialChange;

/// One row of the Team tab: an agent, what it is on, and what drives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamRow<'a> {
    pub agent: &'a AgentRecord,
    pub position: &'a Position,
    pub parent: Option<AgentId>,
    /// The range in force, which for a worker without its own is its parent's.
    pub effort: EffortRange,
    pub task: Option<&'a TaskRecord>,
    pub progress: Option<Percent>,
    pub driver: Option<&'a DriverRecord>,
    pub slots: Slots,
}

/// How many tasks an agent may run at once, and the tasks it holds against that: in progress,
/// stopped by the builder, which hold no slot, and waiting in its queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    /// How many tasks it may have In progress at once: its `max_concurrency`.
    pub max: u32,
    /// Its tasks In progress that no stop covers and no open task under it, counting a Pending
    /// one x100 started it on and it has not started yet. A parent whose children are being
    /// worked is the children's work, not its own.
    pub active: u32,
    pub stopped: u32,
    /// Its Pending tasks x100 has not started it on yet.
    pub queued: u32,
    /// Its own tasks In review, every review state counted: review rework costs context.
    pub reviewing: u32,
}

impl Slots {
    /// How many more tasks x100 may start it on: none while it has [`IN_REVIEW_LIMIT`] In review.
    /// Asking for review is never held back by this.
    pub fn free(&self) -> u32 {
        if self.reviewing >= IN_REVIEW_LIMIT {
            return 0;
        }
        self.max.saturating_sub(self.active)
    }

    /// As the team list and the start pack say it: "1 of 2 in progress, 1 of 3 in review, 1
    /// stopped, 2 pending", or "2 of 1 in progress" for an agent over its limit.
    pub fn words(&self) -> String {
        let mut words = format!("{} of {} in progress", self.active, self.max);
        if self.reviewing > 0 {
            words.push_str(&format!(
                ", {} of {IN_REVIEW_LIMIT} in review",
                self.reviewing
            ));
        }
        if self.stopped > 0 {
            words.push_str(&format!(", {} stopped", self.stopped));
        }
        if self.queued > 0 {
            words.push_str(&format!(", {} pending", self.queued));
        }
        words
    }
}

/// How many of its own tasks an agent may have In review before x100 starts it on nothing new.
/// Review rework costs context. **Proposed by the builder, 2026-12-01.**
pub const IN_REVIEW_LIMIT: u32 = 3;

/// How many reports may wait on an agent's review before x100 starts it on nothing new of its
/// own: reviews are woken before new work. **Proposed by the builder, 2026-12-01.**
pub const REVIEWS_WAITING_LIMIT: u32 = 3;

/// Spend against a budget, and whether that budget now stops new turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetLine {
    pub spent: Money,
    pub budget: Money,
    pub stopped: bool,
}

/// Role tier for prompt cache efficiency reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoleGroup {
    Chief,
    Leads,
    Workers,
}

impl RoleGroup {
    pub const ALL: [RoleGroup; 3] = [RoleGroup::Chief, RoleGroup::Leads, RoleGroup::Workers];

    pub fn label(self) -> &'static str {
        match self {
            RoleGroup::Chief => "Chief",
            RoleGroup::Leads => "Leads",
            RoleGroup::Workers => "Workers",
        }
    }
}

/// Prompt cache and session continuity figures for one role group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleCache {
    pub role: RoleGroup,
    pub usage: Usage,
    /// `cache_read / all_input` as a percentage, or `None` when no input tokens have been spent.
    pub hit_rate: Option<Percent>,
    /// Work drivers started in this role group, and how many resumed a prior provider session.
    pub drivers: u32,
    pub resumed: u32,
    /// Work turns run, and how many ran on an already-warm driver (beyond a driver's first turn).
    pub turns: u32,
    pub warm_turns: u32,
}

/// Prompt cache and session continuity summary derived from the folded project log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheSummary {
    pub hit_rate: Option<Percent>,
    pub turns: u32,
    pub warm_turns: u32,
    pub cold_starts: u32,
    pub resumed_starts: u32,
    pub by_role: [RoleCache; 3],
}

fn cache_hit_rate(u: &Usage) -> Option<Percent> {
    let total = u.all_input();
    if total == 0 {
        return None;
    }
    let pct = ((u128::from(u.cache_read) * 100) / u128::from(total)).min(100) as u8;
    Percent::new(pct).ok()
}

/// The Budget tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetView {
    pub project: BudgetLine,
    pub lab: BudgetLine,
    /// Every lead the team has had. A retired lead's line keeps its spend and stops.
    pub leads: BTreeMap<AgentId, BudgetLine>,
    pub agents: BTreeMap<AgentId, Spent>,
    pub usage: Usage,
    pub cache: CacheSummary,
}

impl ProjectState {
    /// The last event applied, from which a client follows the log.
    pub fn seq(&self) -> Option<Seq> {
        self.seq
    }

    /// `None` until the log creates the project.
    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// What has been spent, by the project, the lab and each lead's branch.
    pub fn spend(&self) -> &crate::ledger::Spend {
        &self.spend
    }

    pub fn agents(&self) -> impl Iterator<Item = &AgentRecord> {
        self.agents.values()
    }

    pub fn agent(&self, id: AgentId) -> Option<&AgentRecord> {
        self.agents.get(&id)
    }

    /// Every driver the project has had, live or not.
    pub fn drivers(&self) -> impl Iterator<Item = &DriverRecord> {
        self.drivers.values()
    }

    pub fn driver(&self, id: DriverId) -> Option<&DriverRecord> {
        self.drivers.get(&id)
    }

    pub fn tasks(&self) -> impl Iterator<Item = &TaskRecord> {
        self.tasks.values()
    }

    pub fn task(&self, id: TaskId) -> Option<&TaskRecord> {
        self.tasks.get(&id)
    }

    /// Messages between agents, and between the builder and the CEO.
    pub fn messages(&self) -> impl Iterator<Item = &MessageRecord> {
        self.messages.values()
    }

    pub fn message(&self, id: MessageId) -> Option<&MessageRecord> {
        self.messages.get(&id)
    }

    /// The chat with the CEO, oldest first.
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

    /// The approved actions of `agent` for exactly `permit` that were neither carried out nor
    /// failed, oldest first. Kept as events are folded, so the gate's lookup on every request does
    /// not grow with the log.
    pub fn unused_approvals(
        &self,
        agent: AgentId,
        permit: &Permit,
    ) -> impl Iterator<Item = ActionId> {
        self.gate.unused(agent, permit)
    }

    /// Whether the builder has approved a request out to `host`, given as [`normal_host`] gives
    /// it. A request the classifier let through does not count.
    ///
    /// [`normal_host`]: crate::action::normal_host
    pub fn host_approved(&self, host: &str) -> bool {
        self.gate.is_familiar(host)
    }

    /// Whether `agent` has ever been assigned a task, whatever has become of it since.
    pub fn ever_assigned(&self, agent: AgentId) -> bool {
        self.gate.was_assigned(agent)
    }

    pub fn specs(&self) -> impl Iterator<Item = &SpecRecord> {
        self.specs.values()
    }

    pub fn spec(&self, kind: SpecKind) -> Option<&SpecRecord> {
        self.specs.get(&kind)
    }

    /// The files the project holds now. A removed file is gone from here and stays in the Log.
    pub fn files(&self) -> impl Iterator<Item = &FileRecord> {
        self.files.values()
    }

    pub fn file(&self, id: FileId) -> Option<&FileRecord> {
        self.files.get(&id)
    }

    pub fn trials(&self) -> impl Iterator<Item = &TrialRecord> {
        self.trials.values()
    }

    pub fn trial(&self, id: TrialId) -> Option<&TrialRecord> {
        self.trials.get(&id)
    }

    /// Skill changes that reached a main branch, by a trial or directly, the latest per skill.
    pub fn skills(&self) -> &[SkillRecord] {
        &self.skills
    }

    /// The driver acting for `agent` now: its most recent live work driver. Lab drivers never act
    /// for it.
    pub fn acting_driver(&self, agent: AgentId) -> Option<DriverId> {
        let a = self.agents.get(&agent)?;
        a.drivers.iter().rev().copied().find(|d| {
            self.drivers
                .get(d)
                .is_some_and(|r| r.driver.purpose == Purpose::Work && r.state.is_live())
        })
    }

    /// All live work drivers currently acting for `agent` (more than one when `max_concurrency > 1`).
    pub fn acting_drivers(&self, agent: AgentId) -> Vec<DriverId> {
        let Some(a) = self.agents.get(&agent) else {
            return Vec::new();
        };
        a.drivers
            .iter()
            .copied()
            .filter(|d| {
                self.drivers
                    .get(d)
                    .is_some_and(|r| r.driver.purpose == Purpose::Work && r.state.is_live())
            })
            .collect()
    }

    /// The live work driver acting for `agent` on `task`, by [`crate::driver::acts_for`] (or any
    /// live work driver when `task` is `None`).
    pub fn acting_driver_for(&self, agent: AgentId, task: Option<TaskId>) -> Option<DriverId> {
        let a = self.agents.get(&agent)?;
        a.drivers.iter().rev().copied().find(|d| {
            self.drivers.get(d).is_some_and(|r| {
                r.driver.purpose == Purpose::Work
                    && r.state.is_live()
                    && task.is_none_or(|t| r.task == Some(t))
            })
        })
    }

    /// The task `agent` took up last among those it has in progress.
    pub fn current_task(&self, agent: AgentId) -> Option<&TaskRecord> {
        let id = self.agents.get(&agent)?.open_tasks.last()?;
        self.tasks.get(id)
    }

    pub fn row(&self, agent: AgentId) -> Option<TeamRow<'_>> {
        let team = &self.project.as_ref()?.team;
        let task = self.current_task(agent);
        Some(TeamRow {
            agent: self.agents.get(&agent)?,
            position: team.position(agent)?,
            parent: team.parent(agent),
            effort: team.effort(agent)?,
            task,
            progress: task.and_then(|t| t.progress.as_ref()?.done),
            driver: self.acting_driver(agent).and_then(|d| self.drivers.get(&d)),
            slots: self.slots(agent)?,
        })
    }

    /// `agent`'s slots: its `max_concurrency`, and its tasks in progress, stopped and queued.
    pub fn slots(&self, agent: AgentId) -> Option<Slots> {
        let a = self.agents.get(&agent)?;
        let mut slots = Slots {
            max: a.max_concurrency.max(1),
            active: 0,
            stopped: 0,
            queued: 0,
            reviewing: 0,
        };
        let open_below = |t: &TaskRecord| {
            t.children
                .iter()
                .any(|c| self.tasks.get(c).is_some_and(|c| !c.state.is_finished()))
        };
        for t in self.tasks.values() {
            if t.state.assignment().is_none_or(|x| x.assignee != agent) {
                continue;
            }
            let started = matches!(t.state, TaskState::InProgress(_))
                || (matches!(t.state, TaskState::Pending(_)) && t.scheduled == Some(agent));
            match &t.state {
                _ if started && self.stop_covering(t.task.id).is_some() => slots.stopped += 1,
                TaskState::Pending(_) if t.scheduled == Some(agent) => slots.active += 1,
                TaskState::Pending(_) => slots.queued += 1,
                TaskState::InProgress(_) if !open_below(t) => slots.active += 1,
                TaskState::InReview(..) if !open_below(t) => slots.reviewing += 1,
                _ => {}
            }
        }
        Some(slots)
    }

    /// Whether `agent` gives out work: the chief, a lead or a manager worker. Only a worker that
    /// manages no one is held to its one In progress and three In review.
    pub fn manages(&self, agent: AgentId) -> bool {
        !matches!(
            self.project.as_ref().and_then(|p| p.team.position(agent)),
            Some(Position::Worker { manager: false, .. })
        )
    }

    /// How many reports wait on `agent`'s review now.
    pub fn reviews_waiting(&self, agent: AgentId) -> u32 {
        self.tasks
            .values()
            .filter(|t| {
                matches!(&t.state, TaskState::InReview(a, _, ReviewState::Requested)
                    if a.reviewer() == Party::Agent(agent))
            })
            .count() as u32
    }

    /// Whether nothing is started on `agent` while the builder has it stopped. A stop of one
    /// of its tasks frees that task's slot and holds nothing back.
    fn promotion_held(&self, agent: AgentId) -> bool {
        self.stops()
            .contains_key(&crate::control::StopTarget::Agent(agent))
    }

    /// `agent`'s Pending tasks in the order x100 starts it on them: urgent, then normal, then
    /// later, and within a priority the one assigned first.
    pub fn queue(&self, agent: AgentId) -> Vec<TaskId> {
        let Some(a) = self.agents.get(&agent) else {
            return Vec::new();
        };
        let mut queue: Vec<&TaskRecord> =
            a.queued.iter().filter_map(|t| self.tasks.get(t)).collect();
        queue.sort_by_key(|r| (std::cmp::Reverse(r.priority), r.queued, r.seq));
        queue.into_iter().map(|r| r.task.id).collect()
    }

    /// `agent`'s queue as a list says it, one line for each task in the order they start, each
    /// with its number, id, title and any marks: "T-005 tsk_… (Add search), urgent".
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

    /// The scheduler's sweep: the tasks x100 starts their assignees on now, each with its
    /// assignee. For each worker that manages no one, as many of its Pending tasks, from the head
    /// of its queue, as it has room for: fewer In progress than its `max_concurrency` and fewer
    /// than [`IN_REVIEW_LIMIT`] of its own In review. A manager is started on all of them. Nobody
    /// is started on new work while [`REVIEWS_WAITING_LIMIT`] reports wait on its review. Nothing goes to an agent the builder stopped. A task given to another agent, In
    /// progress or In review, goes to its new assignee whatever its room, since the work is
    /// already under way.
    pub fn promotions(&self) -> Vec<(TaskId, AgentId)> {
        let mut out = Vec::new();
        for a in self.agents.values() {
            if self.promotion_held(a.id) {
                continue;
            }
            for t in self.tasks.values() {
                if let Some(x) = t.state.assignment()
                    && x.assignee == a.id
                    && !matches!(t.state, TaskState::Pending(_))
                    && !t.state.is_finished()
                    && t.scheduled.is_some_and(|s| s != a.id)
                {
                    out.push((t.task.id, a.id));
                }
            }
            if a.queued.is_empty() || self.reviews_waiting(a.id) >= REVIEWS_WAITING_LIMIT {
                continue;
            }
            // A manager holds its tasks while the work it gives out is done below it, so it is
            // started on every one; a worker that manages no one, as its room allows.
            let room = if self.manages(a.id) {
                usize::MAX
            } else {
                self.slots(a.id).map_or(0, |s| s.free() as usize)
            };
            out.extend(
                self.queue(a.id)
                    .into_iter()
                    .filter(|t| self.tasks.get(t).is_some_and(|r| r.scheduled != Some(a.id)))
                    .take(room)
                    .map(|t| (t, a.id)),
            );
        }
        out
    }

    /// The agents `agent` runs, retired ones left out.
    pub fn children(&self, agent: AgentId) -> Vec<AgentId> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        project
            .team
            .children(agent)
            .filter(|c| !project.team.is_retired(*c))
            .collect()
    }

    /// The trail from the CEO down to `agent`, both ends included.
    pub fn trail(&self, agent: AgentId) -> Vec<AgentId> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let mut trail = vec![agent];
        while let Some(parent) = trail.last().and_then(|a| project.team.parent(*a)) {
            if trail.contains(&parent) {
                break;
            }
            trail.push(parent);
        }
        trail.reverse();
        trail
    }

    /// The drivers list: every live driver in the project, warm ones included.
    pub fn live_drivers(&self) -> impl Iterator<Item = &DriverRecord> {
        self.drivers.values().filter(|d| d.state.is_live())
    }

    /// The jobs `agent` scheduled that can still fire, which the builder may cancel from its view.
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

    /// The trials about `agent`'s skills or memories: its own skills, the shared skills it has
    /// loaded, and compactions of its memory. Whether each changed it is in its state.
    pub fn trials_about(&self, agent: AgentId) -> impl Iterator<Item = &TrialRecord> {
        let loaded: Vec<_> = self
            .agents
            .get(&agent)
            .map(|a| a.skills.iter().map(|l| l.skill.clone()).collect())
            .unwrap_or_default();
        self.trials.values().filter(move |t| match &t.trial.change {
            TrialChange::EditSkill { skill, .. } | TrialChange::NewSkill { skill, .. } => {
                skill.scope == SkillScope::Agent(agent) || loaded.contains(skill)
            }
            TrialChange::CompactMemory { agent: a, .. } => *a == agent,
        })
    }

    /// Whether the Tasks tab puts a live dot on a task: its assignee is on it, by
    /// [`Self::assignee_on`], and at work.
    pub fn task_is_live(&self, task: TaskId) -> bool {
        match self.tasks.get(&task).and_then(|t| t.state.worked_by()) {
            Some(agent) => self.assignee_on(task) && self.at_work(agent),
            None => false,
        }
    }

    /// The liveness of a task whose worker has the turn (In progress, or In review with changes
    /// requested): whether its assignee is on it by [`Self::assignee_on`], or a task under it is,
    /// so the work it holds is being done below it. Liveness is apart from the status: a task
    /// stays In progress while nobody is on it, and the interfaces flag it as waiting.
    pub fn task_on(&self, task: TaskId) -> bool {
        let Some(rec) = self.tasks.get(&task) else {
            return false;
        };
        rec.state.worked_by().is_some()
            && (self.assignee_on(task) || rec.children.iter().any(|c| self.task_on(*c)))
    }

    /// Whether the assignee of `task`, whose turn it is, is on it now. It is when no stop of
    /// the builder's holds it and:
    ///
    /// - it is Working, and one of its live work drivers acts for the task by
    ///   [`crate::driver::acts_for`]: a turn on it runs, starts, or is about to start;
    /// - it is Waiting on its own waits, and the task is the one it took up last, or a live driver
    ///   of its acts for it: it called `wait` inside the task, and the wait outlives the driver;
    /// - it is Waiting for a driver, the task is the one it took up last, and the wait clears by
    ///   itself (capacity or a round's end) and has not passed its deadline.
    ///
    /// Anything else is not on it: an agent idle, planned or retired, one whose driver failed and
    /// none replaced it, one held after its drivers kept failing, one waiting for a driver only the
    /// builder can unblock or past its deadline, and one at work on another of its tasks.
    pub fn assignee_on(&self, task: TaskId) -> bool {
        use crate::agent::Waiting;
        use crate::driver::{DriverWait, acts_for};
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
            agent.drivers.iter().any(|d| {
                self.drivers.get(d).is_some_and(|r| {
                    r.driver.purpose == Purpose::Work
                        && r.state.is_live()
                        && acts_for(agent.max_concurrency, r.driver.task, current) == Some(task)
                })
            })
        };
        match &agent.state {
            AgentState::Working => drives(),
            AgentState::Waiting(Waiting::OnWaits) => current == Some(task) || drives(),
            AgentState::Waiting(Waiting::ForDriver(why)) => {
                current == Some(task)
                    && matches!(
                        DriverWait::of(why),
                        DriverWait::Queued { .. } | DriverWait::RoundEnd
                    )
                    && !self.driver_wait_overdue.contains_key(&agent.id)
            }
            AgentState::Planned | AgentState::Idle | AgentState::Retired => false,
        }
    }

    /// Whether `agent` is at work: working, and neither held by a stop nor, in a paused project,
    /// without a turn still running.
    fn at_work(&self, agent: AgentId) -> bool {
        let working = self
            .agents
            .get(&agent)
            .is_some_and(|r| r.state == AgentState::Working);
        let running = || {
            self.acting_driver(agent)
                .and_then(|d| self.drivers.get(&d))
                .is_some_and(|d| d.state == crate::driver::DriverState::Running)
        };
        working && self.stop_holding(agent).is_none() && (!self.is_paused() || running())
    }

    /// The chief's questions to the builder that the builder has not answered, oldest first: what
    /// the list of what waits for the builder shows, one item each, however many are open.
    ///
    /// A wait on a reply does not make the message a question. A written question stays open
    /// until the builder replies to it, whether or not the chief waits on it.
    pub fn open_questions(&self) -> impl Iterator<Item = &MessageRecord> {
        let mut open: Vec<MessageId> = Vec::new();
        for e in &self.chat {
            let super::records::ChatItem::Message(id) = e.item else {
                continue;
            };
            let Some(m) = self.messages.get(&id) else {
                continue;
            };
            match m.message.route {
                Route::CeoToBuilder if m.message.is_builder_question() => open.push(id),
                Route::BuilderToCeo => {
                    if let Some(q) = m.message.in_reply_to {
                        open.retain(|o| *o != q);
                    }
                }
                _ => {}
            }
        }
        open.into_iter()
            .filter_map(|id| self.messages.get(&id))
            .filter(|m| m.reply.is_none())
    }

    /// Questions the CEO waits on, with no reply yet: what tells a steer from an answer in the
    /// signals, which read only when a message came, never its words.
    pub(super) fn awaited_questions(&self) -> impl Iterator<Item = &MessageRecord> {
        self.messages
            .values()
            .filter(|m| m.awaited && m.reply.is_none() && m.message.is_builder_question())
    }

    /// Actions waiting for the builder's Approve or Deny.
    pub fn held_actions(&self) -> impl Iterator<Item = &ActionRecord> {
        self.actions
            .values()
            .filter(|a| a.state == ActionState::Held)
    }

    /// The sidebar's live indicator: some agent is at work.
    pub fn is_live(&self) -> bool {
        self.agents.keys().any(|a| self.at_work(*a))
    }

    /// The sidebar's agent count: the team without its retired members.
    pub fn agent_count(&self) -> usize {
        self.agents
            .values()
            .filter(|a| a.state != AgentState::Retired)
            .count()
    }

    pub fn budget(&self) -> Option<BudgetView> {
        let project = self.project.as_ref()?;
        let budgets = Budgets::in_force(&project.settings, &project.team);
        let line = |payer: Payer, budget: Money| BudgetLine {
            spent: self.spend.of(payer),
            budget,
            stopped: budgets.admits(&self.spend, payer).is_err(),
        };
        let leads = project
            .team
            .members()
            .filter_map(|(id, p)| match p {
                Position::Lead { budget, .. } => Some((id, line(Payer::Lead(id), *budget))),
                _ => None,
            })
            .collect();
        let cache = self.cache_summary(&project.team);
        Some(BudgetView {
            project: line(Payer::Project, budgets.project),
            lab: line(Payer::Lab, budgets.lab),
            leads,
            agents: self.agents.values().map(|a| (a.id, a.spent)).collect(),
            usage: self.usage,
            cache,
        })
    }

    fn cache_summary(&self, team: &crate::team::Team) -> CacheSummary {
        let mut by_role = RoleGroup::ALL.map(|role| RoleCache {
            role,
            usage: Usage::default(),
            hit_rate: None,
            drivers: 0,
            resumed: 0,
            turns: 0,
            warm_turns: 0,
        });
        let mut turns = 0u32;
        let mut warm_turns = 0u32;
        let mut cold_starts = 0u32;
        let mut resumed_starts = 0u32;

        for rec in self.drivers.values() {
            if rec.driver.purpose != Purpose::Work {
                continue;
            }
            let idx = match team.position(rec.driver.agent) {
                Some(Position::Ceo { .. }) => 0,
                Some(Position::Lead { .. }) => 1,
                _ => 2,
            };
            let bucket = &mut by_role[idx];
            bucket.usage += rec.spent.usage;
            bucket.drivers = bucket.drivers.saturating_add(1);
            let is_resumed = matches!(rec.driver.why, StartReason::Resumed { .. });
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
        for bucket in &mut by_role {
            bucket.hit_rate = cache_hit_rate(&bucket.usage);
        }
        CacheSummary {
            hit_rate: cache_hit_rate(&self.usage),
            turns,
            warm_turns,
            cold_starts,
            resumed_starts,
            by_role,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Driver, DriverEvent, RetireReason, View};
    use crate::effort::Effort;
    use crate::event::{Envelope, ProjectEvent, Seq};
    use crate::harness::ModelName;
    use crate::id::{HarnessId, MachineId};
    use crate::ledger::{Charge, ChargeSource, CostBasis};
    use crate::party::Actor;
    use crate::testing::fernleaf;

    #[test]
    fn budget_cache_summary_tracks_hit_rate_warm_turns_resumed_starts_and_roles() {
        let f = fernleaf();
        let mut s = ProjectState::fold(&f.log).expect("fernleaf folds");
        let mut seq = s.seq().unwrap().0;
        let at = f.log.last().unwrap().at;
        // Retire any drivers left live by the fernleaf fixture before starting new ones.
        let live: Vec<DriverId> = s
            .drivers()
            .filter(|d| d.state.is_live())
            .map(|d| d.driver.id)
            .collect();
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
            push(ProjectEvent::Driver {
                driver: id,
                event: DriverEvent::Retired(RetireReason::WarmTooLong),
            });
        }

        let d_ceo_1 = DriverId::from_u128(9001);
        let d_ceo_2 = DriverId::from_u128(9002);
        let d_lead = DriverId::from_u128(9003);
        let mk = |id, agent, why| Driver {
            id,
            agent,
            harness: HarnessId::from_u128(1),
            model: ModelName("m".into()),
            effort: Effort::Medium,
            machine: MachineId::from_u128(1),
            purpose: Purpose::Work,
            view: View::Headless,
            why,
            chosen: Default::default(),
            task: None,
        };
        // Cold CEO driver with 2 turns (1 warm turn), then evicted and resumed with 1 turn.
        push(ProjectEvent::DriverStarted(mk(
            d_ceo_1,
            f.ceo,
            StartReason::Wake,
        )));
        push(ProjectEvent::Driver {
            driver: d_ceo_1,
            event: DriverEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Driver {
            driver: d_ceo_1,
            event: DriverEvent::TurnEnded,
        });
        push(ProjectEvent::Driver {
            driver: d_ceo_1,
            event: DriverEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Driver {
            driver: d_ceo_1,
            event: DriverEvent::TurnEnded,
        });
        push(ProjectEvent::Charged(Charge {
            payer: Payer::Project,
            source: ChargeSource::Turn {
                driver: d_ceo_1,
                agent: f.ceo,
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
        push(ProjectEvent::Driver {
            driver: d_ceo_1,
            event: DriverEvent::Retired(RetireReason::SlotNeeded),
        });
        push(ProjectEvent::DriverStarted(mk(
            d_ceo_2,
            f.ceo,
            StartReason::Resumed { from: d_ceo_1 },
        )));
        push(ProjectEvent::Driver {
            driver: d_ceo_2,
            event: DriverEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Driver {
            driver: d_ceo_2,
            event: DriverEvent::TurnEnded,
        });
        push(ProjectEvent::DriverStarted(mk(
            d_lead,
            f.tech,
            StartReason::Wake,
        )));
        push(ProjectEvent::Driver {
            driver: d_lead,
            event: DriverEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Driver {
            driver: d_lead,
            event: DriverEvent::TurnEnded,
        });
        push(ProjectEvent::Charged(Charge {
            payer: Payer::Lead(f.tech),
            source: ChargeSource::Turn {
                driver: d_lead,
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
        let chief = &cache.by_role[0];
        assert_eq!(chief.role, RoleGroup::Chief);
        assert_eq!(chief.resumed, 1);
        assert!(chief.warm_turns >= 1);
        assert!(chief.hit_rate.is_some());
        let leads = &cache.by_role[1];
        assert_eq!(leads.role, RoleGroup::Leads);
        assert!(leads.drivers >= 1);
        assert!(leads.hit_rate.is_some());
    }
}
