use std::collections::BTreeMap;

use super::project::{Project, ProjectState};
use super::records::{
    ActionRecord, AgentRecord, ChatEntry, FileRecord, JobRecord, LeaseRecord, MessageRecord,
    RunRecord, SkillRecord, Spent, TaskRecord,
};
use crate::action::{ActionState, Permit};
use crate::agent::{AgentState, Position};
use crate::effort::EffortRange;
use crate::event::Seq;
use crate::id::{ActionId, AgentId, FileId, JobId, MessageId, RunId, TaskId};
use crate::job::{JobState, ProjectJob};
use crate::ledger::{Budgets, Payer};
use crate::message::Route;
use crate::money::{Money, Percent, Usage};
use crate::party::Party;
use crate::run::{Lease, LeaseStart};
use crate::task::{ReviewState, TaskState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamRow<'a> {
    pub agent: &'a AgentRecord,
    pub position: &'a Position,
    pub parent: Option<AgentId>,
    pub effort: EffortRange,
    pub task: Option<&'a TaskRecord>,
    pub progress: Option<Percent>,
    pub lease: Option<&'a LeaseRecord>,
    pub slots: Slots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    pub max: u32,
    pub active: u32,
    pub stopped: u32,
    pub queued: u32,
    pub reviewing: u32,
}

impl Slots {
    pub fn free(&self) -> u32 {
        if self.reviewing >= IN_REVIEW_LIMIT {
            return 0;
        }
        self.max.saturating_sub(self.active)
    }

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

pub(crate) const IN_REVIEW_LIMIT: u32 = 3;

pub(crate) const REVIEWS_WAITING_LIMIT: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetLine {
    pub spent: Money,
    pub budget: Money,
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoleGroup {
    Lead,
    TeamLeads,
    Workers,
}

impl RoleGroup {
    pub const ALL: [RoleGroup; 3] = [RoleGroup::Lead, RoleGroup::TeamLeads, RoleGroup::Workers];

    pub fn label(self) -> &'static str {
        match self {
            RoleGroup::Lead => "Project lead",
            RoleGroup::TeamLeads => "Team leads",
            RoleGroup::Workers => "Workers",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleCache {
    pub role: RoleGroup,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetView {
    pub project: BudgetLine,
    pub team_leads: BTreeMap<AgentId, BudgetLine>,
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

    pub fn spend(&self) -> &crate::ledger::Spend {
        &self.spend
    }

    pub fn agents(&self) -> impl Iterator<Item = &AgentRecord> {
        self.agents.values()
    }

    pub fn agent(&self, id: AgentId) -> Option<&AgentRecord> {
        self.agents.get(&id)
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

    pub fn run_task(&self, agent: AgentId, task: Option<TaskId>) -> Option<TaskId> {
        let is_lead = self.project().is_some_and(|p| p.team.lead() == agent);
        task.filter(|_| !is_lead)
    }

    pub fn next_lease(&self, agent: AgentId, task: Option<TaskId>, fresh: RunId) -> Lease {
        let open = self.open_run(agent, self.run_task(agent, task));
        crate::run::next_lease(open.map(|r| (r.run.id, r.generations)), fresh)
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
        self.messages.values()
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

    pub fn ever_assigned(&self, agent: AgentId) -> bool {
        self.gate.was_assigned(agent)
    }

    pub fn files(&self) -> impl Iterator<Item = &FileRecord> {
        self.files.values()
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
            lease: self.acting_lease(agent).and_then(|d| self.leases.get(&d)),
            slots: self.slots(agent)?,
        })
    }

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

    pub fn manages(&self, agent: AgentId) -> bool {
        !matches!(
            self.project.as_ref().and_then(|p| p.team.position(agent)),
            Some(Position::Worker { manager: false, .. })
        )
    }

    pub(crate) fn reviews_waiting(&self, agent: AgentId) -> u32 {
        self.tasks
            .values()
            .filter(|t| {
                matches!(&t.state, TaskState::InReview(a, _, ReviewState::Requested)
                    if a.reviewer() == Party::Agent(agent))
            })
            .count() as u32
    }

    fn promotion_held(&self, agent: AgentId) -> bool {
        self.stops()
            .contains_key(&crate::control::StopTarget::Agent(agent))
    }

    pub fn queue(&self, agent: AgentId) -> Vec<TaskId> {
        let Some(a) = self.agents.get(&agent) else {
            return Vec::new();
        };
        let mut queue: Vec<&TaskRecord> =
            a.queued.iter().filter_map(|t| self.tasks.get(t)).collect();
        queue.sort_by_key(|r| (std::cmp::Reverse(r.priority), r.queued, r.seq));
        queue.into_iter().map(|r| r.task.id).collect()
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
                    r.state.is_live()
                        && acts_for(agent.max_concurrency, r.run.task, current) == Some(task)
                })
            })
        };
        match &agent.state {
            AgentState::Working => drives(),
            AgentState::Waiting(Waiting::OnWaits) => current == Some(task) || drives(),
            AgentState::Waiting(Waiting::ForRoom(why)) => {
                current == Some(task)
                    && matches!(
                        RoomWait::of(why),
                        RoomWait::Queued { .. } | RoomWait::RoundEnd
                    )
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
        let mut open: Vec<MessageId> = Vec::new();
        for e in &self.chat {
            let super::records::ChatItem::Message(id) = e.item else {
                continue;
            };
            let Some(m) = self.messages.get(&id) else {
                continue;
            };
            match m.message.route {
                Route::LeadToBuilder if m.message.is_builder_question() => open.push(id),
                Route::BuilderToLead => {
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
        let budgets = Budgets::in_force(&project.settings, &project.team);
        let line = |payer: Payer, budget: Money| BudgetLine {
            spent: self.spend.of(payer),
            budget,
            stopped: budgets.admits(&self.spend, payer).is_err(),
        };
        let team_leads = project
            .team
            .members()
            .filter_map(|(id, p)| match p {
                Position::TeamLead { budget, .. } => Some((id, line(Payer::TeamLead(id), *budget))),
                _ => None,
            })
            .collect();
        let cache = self.cache_summary(&project.team);
        Some(BudgetView {
            project: line(Payer::Project, budgets.project),
            team_leads,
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
            let idx = match team.position(rec.run.agent) {
                Some(Position::Lead { .. }) => 0,
                Some(Position::TeamLead { .. }) => 1,
                _ => 2,
            };
            let bucket = &mut by_role[idx];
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

    #[test]
    fn no_role_group_says_the_retired_title() {
        for group in RoleGroup::ALL {
            assert!(
                !group
                    .label()
                    .to_lowercase()
                    .contains(crate::testing::RETIRED_TITLE)
            );
        }
        assert_eq!(RoleGroup::Lead.label(), "Project lead");
        assert_eq!(RoleGroup::TeamLeads.label(), "Team leads");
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
    fn budget_cache_summary_tracks_hit_rate_warm_turns_resumed_starts_and_roles() {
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
            let run = s.open_run(agent, None).expect("an open run");
            Lease {
                run: run.run.id,
                generation: run.generations + 1,
            }
        };
        let d_lead_1 = next_of(f.lead);
        let d_lead_2 = d_lead_1.next();
        let d_team_lead = next_of(f.tech);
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
            payer: Payer::Project,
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
        push(mk(d_team_lead, LeaseStart::Wake));
        push(ProjectEvent::Lease {
            lease: d_team_lead,
            event: LeaseEvent::TurnStarted { given: vec![] },
        });
        push(ProjectEvent::Lease {
            lease: d_team_lead,
            event: LeaseEvent::TurnEnded,
        });
        push(ProjectEvent::Charged(Charge {
            payer: Payer::TeamLead(f.tech),
            source: ChargeSource::Turn {
                lease: d_team_lead,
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
        let project_lead = &cache.by_role[0];
        assert_eq!(project_lead.role, RoleGroup::Lead);
        assert_eq!(project_lead.resumed, 1);
        assert!(project_lead.warm_turns >= 1);
        assert!(project_lead.hit_rate.is_some());
        let team_leads = &cache.by_role[1];
        assert_eq!(team_leads.role, RoleGroup::TeamLeads);
        assert!(team_leads.leases >= 1);
        assert!(team_leads.hit_rate.is_some());
    }
}
