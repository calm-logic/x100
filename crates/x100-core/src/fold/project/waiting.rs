use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::action::{ActionState, Request};
use crate::after_merge::AfterMergeOutcome;
use crate::agent::{AgentEvent, AgentState, Waiting as AgentWaiting};
use crate::control::StopTarget;
use crate::driver::{
    DriverEvent, DriverWait, FAILURES_BEFORE_HOLDING, Failure, Incompatible, Purpose,
};
use crate::event::ProjectEvent;
use crate::fold::records::ChatItem;
use crate::fold::{Answer, DaemonState};
use crate::git::CommitId;
use crate::harness::Blocked;
use crate::id::{ActionId, AgentId, HarnessId, MessageId, TaskId};
use crate::inbox::InboxItem;
use crate::job::{JobEvent, JobState, ProjectJob, ProjectRoutine};
use crate::ledger::{BudgetReached, Budgets, Payer};
use crate::message::Route;
use crate::money::Money;
use crate::party::Party;
use crate::review::CheckOutcome;
use crate::stuck::StuckWork;
use crate::task::{Outcome, TaskFailure, TaskState};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub kind: WaitingKind,
    pub since: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    Held {
        action: ActionId,
        agent: AgentId,
    },
    Merge {
        action: ActionId,
        task: TaskId,
        agent: AgentId,
    },
    Check {
        task: TaskId,
        agent: AgentId,
        outcome: CheckOutcome,
    },
    Question {
        message: MessageId,
    },
    Budget {
        budget: BudgetReached,
        spent: Money,
        limit: Money,
    },
    Stuck {
        agent: AgentId,
        why: Stuck,
    },
    Stopped {
        target: StopTarget,
    },
    Paused,
    Harness {
        harness: HarnessId,
        why: Blocked,
    },
    AfterMerge {
        commit: CommitId,
        outcome: AfterMergeOutcome,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stuck {
    NoDriver(Vec<Incompatible>),
    WaitedTooLong {
        why: Vec<Incompatible>,
    },
    DriversFailed {
        failures: u32,
        task: Option<TaskId>,
        last: Failure,
        retry_at: Option<Timestamp>,
    },
    GaveUp {
        task: TaskId,
        failure: TaskFailure,
        builders: bool,
    },
    Unanswered {
        messages: Vec<MessageId>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Action(ActionId),
    Check(TaskId),
    Question(MessageId),
    Budget(BudgetReached),
    NoDriver(AgentId),
    GaveUp(TaskId),
    Unanswered(AgentId),
    WaitedTooLong(AgentId),
    DriversFailed(AgentId),
    Stopped(StopTarget),
    Paused,
    Harness(HarnessId),
    AfterMerge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Review,
    Approve,
    Deny,
    SendBack,
    CheckAgain,
    Answer,
    RaiseBudget,
    LookAtAgent,
    StartAgain,
    Resume,
    RunAfterMerge,
    Cancel,
}

impl Waiting {
    pub fn key(&self) -> Key {
        match &self.kind {
            WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. } => {
                Key::Action(*action)
            }
            WaitingKind::Check { task, .. } => Key::Check(*task),
            WaitingKind::Question { message } => Key::Question(*message),
            WaitingKind::Budget { budget, .. } => Key::Budget(*budget),
            WaitingKind::Stuck { agent, why } => match why {
                Stuck::NoDriver(_) => Key::NoDriver(*agent),
                Stuck::GaveUp { task, .. } => Key::GaveUp(*task),
                Stuck::Unanswered { .. } => Key::Unanswered(*agent),
                Stuck::WaitedTooLong { .. } => Key::WaitedTooLong(*agent),
                Stuck::DriversFailed { .. } => Key::DriversFailed(*agent),
            },
            WaitingKind::Stopped { target } => Key::Stopped(*target),
            WaitingKind::Paused => Key::Paused,
            WaitingKind::Harness { harness, .. } => Key::Harness(*harness),
            WaitingKind::AfterMerge { .. } => Key::AfterMerge,
        }
    }

    pub fn acts(&self) -> &'static [Act] {
        match &self.kind {
            WaitingKind::Held { .. } => &[Act::Approve, Act::Deny],
            WaitingKind::Merge { .. } => &[Act::Review, Act::Approve, Act::SendBack],
            WaitingKind::Check { .. } => &[Act::Review, Act::CheckAgain, Act::SendBack],
            WaitingKind::Question { .. } => &[Act::Answer],
            WaitingKind::Budget { .. } => &[Act::RaiseBudget],
            WaitingKind::Stuck {
                why: Stuck::Unanswered { .. },
                ..
            } => &[Act::Answer, Act::LookAtAgent],
            WaitingKind::Stuck {
                why: Stuck::GaveUp { builders: true, .. },
                ..
            } => &[Act::Approve, Act::Cancel, Act::LookAtAgent],
            WaitingKind::Stuck { .. } => &[Act::LookAtAgent],
            WaitingKind::Stopped { .. } => &[Act::StartAgain],
            WaitingKind::Paused => &[Act::Resume],
            WaitingKind::Harness { .. } => &[],
            WaitingKind::AfterMerge { .. } => &[Act::RunAfterMerge],
        }
    }

    pub fn agent(&self) -> Option<AgentId> {
        match &self.kind {
            WaitingKind::Held { agent, .. }
            | WaitingKind::Merge { agent, .. }
            | WaitingKind::Check { agent, .. }
            | WaitingKind::Stuck { agent, .. } => Some(*agent),
            WaitingKind::Stopped {
                target: StopTarget::Agent(agent),
            } => Some(*agent),
            _ => None,
        }
    }
}

impl ProjectState {
    pub fn waiting(&self) -> Vec<Waiting> {
        let mut out = Vec::new();
        if let Some(since) = self.paused_since() {
            out.push(Waiting {
                kind: WaitingKind::Paused,
                since,
            });
        }
        self.held(&mut out);
        if let Some(f) = self.project().and_then(|p| p.after_merge.failing.as_ref()) {
            out.push(Waiting {
                kind: WaitingKind::AfterMerge {
                    commit: f.commit.clone(),
                    outcome: f.outcome.clone(),
                },
                since: f.at,
            });
        }
        self.checks_stuck(&mut out);
        self.questions(&mut out);
        self.budgets(&mut out);
        self.stuck(&mut out);
        out.extend(self.stops.iter().map(|(target, r)| Waiting {
            kind: WaitingKind::Stopped { target: *target },
            since: r.at,
        }));
        out.sort_by_key(|w| (w.since, w.key()));
        out
    }

    fn held(&self, out: &mut Vec<Waiting>) {
        for a in self.held_actions() {
            let kind = match a.action.request {
                Request::Merge { task } => WaitingKind::Merge {
                    action: a.action.id,
                    task,
                    agent: a.action.agent,
                },
                _ => WaitingKind::Held {
                    action: a.action.id,
                    agent: a.action.agent,
                },
            };
            debug_assert_eq!(a.state, ActionState::Held);
            out.push(Waiting {
                kind,
                since: a.proposed,
            });
        }
    }

    fn checks_stuck(&self, out: &mut Vec<Waiting>) {
        for task in self.promoting() {
            let (Some(view), Some(rec)) = (self.merge_of(task), self.tasks.get(&task)) else {
                continue;
            };
            let (super::MergeStage::CheckStuck, Some(run), Some(a)) =
                (view.stage(), view.checked, rec.state.assignment())
            else {
                continue;
            };
            let since = rec.thread.iter().rev().find_map(|e| match &e.said {
                crate::comment::Said::Check(r) if r == run => Some(e.at),
                _ => None,
            });
            out.push(Waiting {
                kind: WaitingKind::Check {
                    task,
                    agent: a.assignee,
                    outcome: run.outcome.clone(),
                },
                since: since.unwrap_or(rec.opened),
            });
        }
    }

    fn builder_last_wrote(&self) -> Option<crate::event::Seq> {
        self.chat.iter().rev().find_map(|e| match e.item {
            ChatItem::Message(id) => self
                .messages
                .get(&id)
                .filter(|m| m.message.route == Route::BuilderToCeo)
                .map(|_| e.seq),
            ChatItem::Report { .. } => None,
        })
    }

    fn questions(&self, out: &mut Vec<Waiting>) {
        for m in self.open_questions() {
            out.push(Waiting {
                kind: WaitingKind::Question {
                    message: m.message.id,
                },
                since: m.at,
            });
        }
    }

    fn budgets(&self, out: &mut Vec<Waiting>) {
        let Some(project) = &self.project else {
            return;
        };
        let budgets = Budgets::in_force(&project.settings, &project.team);
        for (budget, since) in &self.budgets_reached {
            let payer = payer(*budget);
            out.push(Waiting {
                kind: WaitingKind::Budget {
                    budget: *budget,
                    spent: self.spend.of(payer),
                    limit: budgets.of(payer),
                },
                since: *since,
            });
        }
    }

    fn stuck(&self, out: &mut Vec<Waiting>) {
        let last = self.builder_last_wrote();
        let ceo = self.project.as_ref().map(|p| p.ceo);
        for a in self.agents.values() {
            let (AgentState::Waiting(AgentWaiting::ForDriver(why)), Some(since)) =
                (&a.state, self.driver_wait_since.get(&a.id))
            else {
                continue;
            };
            let why = if DriverWait::of(why) == DriverWait::Setting {
                Stuck::NoDriver(why.clone())
            } else if self.driver_wait_overdue.contains_key(&a.id) {
                Stuck::WaitedTooLong { why: why.clone() }
            } else {
                continue;
            };
            out.push(Waiting {
                kind: WaitingKind::Stuck { agent: a.id, why },
                since: *since,
            });
        }
        for t in self.tasks.values() {
            let TaskState::InReview(assignment, report, crate::task::ReviewState::Requested) =
                &t.state
            else {
                continue;
            };
            let Outcome::Failed(failure) = &report.outcome else {
                continue;
            };
            if self.reflection_of(t.task.id).is_some() {
                continue;
            }
            let reported = t
                .thread
                .iter()
                .rev()
                .find(|e| matches!(e.said, crate::comment::Said::Report { .. }));
            if assignment.delegator == Party::Builder
                && let (Some(l), Some(r)) = (last, reported)
                && l > r.seq
            {
                continue;
            }
            out.push(Waiting {
                kind: WaitingKind::Stuck {
                    agent: assignment.assignee,
                    why: Stuck::GaveUp {
                        task: t.task.id,
                        failure: failure.clone(),
                        builders: assignment.reviewer() == Party::Builder,
                    },
                },
                since: reported.map_or(t.opened, |r| r.at),
            });
        }
        let on_task = |a: &crate::fold::AgentRecord| {
            a.open_tasks
                .iter()
                .any(|t| self.reflection_of(*t).is_none())
        };
        for a in self.agents.values() {
            let unread = a.inbox.has_waking_item();
            if !unread || a.state == AgentState::Retired || self.stop_holding(a.id).is_some() {
                continue;
            }
            if let Some((run, retry_at)) = self.held_run(a) {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: a.id,
                        why: Stuck::DriversFailed {
                            failures: run.count,
                            task: run.task,
                            last: run.last.clone(),
                            retry_at,
                        },
                    },
                    since: run.since,
                });
            }
        }
        if let Some(ceo) = ceo.and_then(|c| self.agents.get(&c))
            && !on_task(ceo)
            && matches!(
                ceo.state,
                AgentState::Idle | AgentState::Waiting(AgentWaiting::OnWaits)
            )
            && !ceo.inbox.has_waking_item()
        {
            let unread: Vec<_> = self
                .messages
                .values()
                .filter(|m| {
                    m.message.route == Route::BuilderToCeo
                        && m.answer == Answer::Read
                        && self.reminded.contains(&m.message.id)
                })
                .collect();
            if let Some(first) = unread.iter().map(|m| m.at).min() {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: ceo.id,
                        why: Stuck::Unanswered {
                            messages: unread.iter().map(|m| m.message.id).collect(),
                        },
                    },
                    since: first,
                });
            }
        }
    }

    fn held_run(&self, a: &crate::fold::AgentRecord) -> Option<(&FailureRun, Option<Timestamp>)> {
        let run = self.failures_in_row.get(&a.id)?;
        let live = a.drivers.iter().any(|d| {
            self.drivers
                .get(d)
                .is_some_and(|r| r.driver.purpose == Purpose::Work && r.state.is_live())
        });
        let retry_at = self.jobs().find_map(|j| match (&j.job.does, j.state) {
            (
                ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }),
                JobState::Scheduled { due, .. },
            ) if *agent == a.id => Some(due),
            _ => None,
        });
        ((run.counted >= FAILURES_BEFORE_HOLDING || retry_at.is_some())
            && !run.tried_since
            && !live)
            .then_some((run, retry_at))
    }

    pub fn held_since(&self, agent: AgentId) -> Option<Timestamp> {
        let a = self.agents.get(&agent)?;
        let unread = a.inbox.has_waking_item();
        if !unread || a.state == AgentState::Retired || self.stop_holding(agent).is_some() {
            return None;
        }
        self.held_run(a).map(|(run, _)| run.since)
    }

    pub fn driver_wait_since(&self, agent: AgentId) -> Option<Timestamp> {
        self.driver_wait_since.get(&agent).copied()
    }

    pub fn stuck_told(&self, manager: AgentId) -> Option<&crate::stuck::StuckTold> {
        self.stuck_told.get(&manager)
    }

    pub(super) fn note_waiting(&mut self, at: Timestamp, ch: &mut Ch) {
        let Some(project) = &self.project else {
            return;
        };
        let budgets = Budgets::in_force(&project.settings, &project.team);
        let mut lines = vec![BudgetReached::Project];
        lines.extend(project.team.members().filter_map(|(id, p)| {
            matches!(p, crate::agent::Position::Lead { .. }).then_some(BudgetReached::Lead(id))
        }));
        let before = self.budgets_reached.len();
        for line in lines {
            let payer = payer(line);
            let stops = self.spend.of(payer) >= budgets.of(payer);
            if stops {
                self.budgets_reached.entry(line).or_insert(at);
            } else {
                self.budgets_reached.remove(&line);
            }
        }
        let leads: Vec<_> = project.team.members().map(|(id, _)| id).collect();
        self.budgets_reached.retain(|b, _| match b {
            BudgetReached::Lead(l) => leads.contains(l) && !project.team.is_retired(*l),
            _ => true,
        });
        if self.budgets_reached.len() != before {
            ch.part(ProjectPart::Budget);
        }
        for a in self.agents.values() {
            if matches!(a.state, AgentState::Waiting(AgentWaiting::ForDriver(_))) {
                self.driver_wait_since.entry(a.id).or_insert(at);
            } else {
                self.driver_wait_since.remove(&a.id);
                self.driver_wait_overdue.remove(&a.id);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureRun {
    pub count: u32,
    pub counted: u32,
    pub since: Timestamp,
    pub tried_since: bool,
    pub last: Failure,
    pub task: Option<TaskId>,
}

impl ProjectState {
    pub(super) fn waiting_after(&mut self, at: Timestamp, event: &ProjectEvent) {
        match event {
            ProjectEvent::Job {
                job,
                event: JobEvent::Fired { .. },
            } => {
                let deadline = match self.jobs.get(job).map(|j| &j.job.does) {
                    Some(ProjectJob::Routine(ProjectRoutine::DriverWaitDeadline { agent })) => {
                        Some(*agent)
                    }
                    _ => None,
                };
                if let Some(agent) = deadline {
                    self.overdue(agent, at);
                }
            }
            ProjectEvent::Agent { agent, event } => {
                if let (AgentEvent::Delivered { what, .. }, Some(run)) =
                    (event, self.failures_in_row.get_mut(agent))
                    && !what.is_failure_notice()
                {
                    run.tried_since = true;
                }
                if matches!(event, AgentEvent::Retired) {
                    self.failures_in_row.remove(agent);
                }
                if let AgentEvent::Delivered {
                    what: InboxItem::Stuck { work, .. },
                    ..
                } = event
                {
                    let keys = work.iter().map(StuckWork::key).collect();
                    self.stuck_told
                        .insert(*agent, crate::stuck::StuckTold { at, keys });
                    for w in work {
                        if let StuckWork::Driver {
                            agent, held: false, ..
                        } = w
                        {
                            self.overdue(*agent, at);
                        }
                    }
                }
            }
            ProjectEvent::Driver { driver, event } => {
                let Some(d) = self
                    .drivers
                    .get(driver)
                    .filter(|d| d.driver.purpose == Purpose::Work)
                else {
                    return;
                };
                let agent = d.driver.agent;
                let task = d.driver.task.or_else(|| {
                    self.agents
                        .get(&agent)
                        .and_then(|a| a.open_tasks.last().copied())
                });
                match event {
                    DriverEvent::Failed(f)
                        if f.counts_against_harness() && f.blocks().is_none() =>
                    {
                        let (count, counted) = self
                            .failures_in_row
                            .get(&agent)
                            .map_or((0, 0), |r| (r.count, r.counted));
                        self.failures_in_row.insert(
                            agent,
                            FailureRun {
                                count: count + 1,
                                counted: counted + u32::from(!f.is_usage_limit()),
                                since: at,
                                tried_since: false,
                                last: f.clone(),
                                task,
                            },
                        );
                    }
                    DriverEvent::TurnEnded => {
                        self.failures_in_row.remove(&agent);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl ProjectState {
    fn overdue(&mut self, agent: AgentId, at: Timestamp) {
        if matches!(
            self.agents.get(&agent).map(|a| &a.state),
            Some(AgentState::Waiting(AgentWaiting::ForDriver(_)))
        ) {
            self.driver_wait_overdue.entry(agent).or_insert(at);
        }
    }
}

impl DaemonState {
    pub fn waiting<'a>(
        &self,
        projects: impl IntoIterator<Item = &'a ProjectState>,
    ) -> Vec<Waiting> {
        let allowed: std::collections::BTreeSet<HarnessId> = projects
            .into_iter()
            .filter_map(|p| p.project.as_ref())
            .flat_map(|p| p.settings.allowed.iter().copied())
            .collect();
        self.blocked()
            .filter(|(h, b)| allowed.contains(h) && (b.why != Blocked::KeyRefused || b.told))
            .map(|(harness, b)| Waiting {
                kind: WaitingKind::Harness {
                    harness,
                    why: b.why,
                },
                since: b.since,
            })
            .collect()
    }
}

fn payer(budget: BudgetReached) -> Payer {
    match budget {
        BudgetReached::Project => Payer::Project,
        BudgetReached::Lead(lead) => Payer::Lead(lead),
    }
}
