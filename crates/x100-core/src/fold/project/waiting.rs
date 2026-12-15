use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::action::{ActionState, Request};
use crate::after_merge::AfterMergeOutcome;
use crate::agent::{AgentEvent, AgentState, Waiting as AgentWaiting};
use crate::control::StopTarget;
use crate::event::{ProjectEvent, Seq};
use crate::fold::records::ChatItem;
use crate::fold::{Answer, DaemonState};
use crate::git::CommitId;
use crate::harness::Blocked;
use crate::id::{ActionId, AgentId, HarnessId, MessageId, RunId, TaskId};
use crate::inbox::InboxItem;
use crate::job::{JobEvent, JobState, ProjectJob, ProjectRoutine};
use crate::message::Route;
use crate::money::Money;
use crate::party::Party;
use crate::review::CheckOutcome;
use crate::run::{Failure, Incompatible, LeaseEvent, RoomWait};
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
        occurrence: Seq,
    },
    AfterMerge {
        commit: CommitId,
        outcome: AfterMergeOutcome,
    },
}

impl WaitingKind {
    pub fn harness_occurrence(&self) -> Option<(HarnessId, Seq)> {
        match *self {
            Self::Harness {
                harness,
                occurrence,
                ..
            } => Some((harness, occurrence)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stuck {
    NoRoom(Vec<Incompatible>),
    WaitedTooLong {
        why: Vec<Incompatible>,
    },
    ConnectionsFailed {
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
    CannotSee {
        task: TaskId,
        run: RunId,
        what: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Action(ActionId),
    Check(TaskId),
    Question(MessageId),
    Budget,
    NoRoom(AgentId),
    GaveUp(TaskId),
    Unanswered(AgentId),
    WaitedTooLong(AgentId),
    ConnectionsFailed(AgentId),
    Stopped(StopTarget),
    Paused,
    Harness(HarnessId),
    AfterMerge,
    CannotSee(RunId),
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
    LookAgain,
}

impl Waiting {
    pub fn sort_oldest_first<T, P: Ord + Copy>(
        asked_in_order: &mut Vec<T>,
        of: impl Fn(&T) -> (P, &Waiting),
    ) {
        let mut questions: BTreeMap<P, (Timestamp, Key)> = BTreeMap::new();
        let mut placed: Vec<_> = std::mem::take(asked_in_order)
            .into_iter()
            .map(|item| {
                let (project, w) = of(&item);
                let (since, key) = match w.kind {
                    WaitingKind::Question { .. } => {
                        let (latest, first) =
                            questions.entry(project).or_insert((w.since, w.key()));
                        *latest = w.since.max(*latest);
                        (*latest, *first)
                    }
                    _ => (w.since, w.key()),
                };
                ((since, project, key), item)
            })
            .collect();
        placed.sort_by_key(|(place, _)| *place);
        asked_in_order.extend(placed.into_iter().map(|(_, item)| item));
    }

    pub fn key(&self) -> Key {
        match &self.kind {
            WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. } => {
                Key::Action(*action)
            }
            WaitingKind::Check { task, .. } => Key::Check(*task),
            WaitingKind::Question { message } => Key::Question(*message),
            WaitingKind::Budget { .. } => Key::Budget,
            WaitingKind::Stuck { agent, why } => match why {
                Stuck::NoRoom(_) => Key::NoRoom(*agent),
                Stuck::GaveUp { task, .. } => Key::GaveUp(*task),
                Stuck::Unanswered { .. } => Key::Unanswered(*agent),
                Stuck::WaitedTooLong { .. } => Key::WaitedTooLong(*agent),
                Stuck::ConnectionsFailed { .. } => Key::ConnectionsFailed(*agent),
                Stuck::CannotSee { run, .. } => Key::CannotSee(*run),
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
            WaitingKind::Stuck {
                why: Stuck::CannotSee { .. },
                ..
            } => &[Act::LookAgain, Act::Approve, Act::Cancel, Act::LookAtAgent],
            WaitingKind::Stuck { .. } => &[Act::LookAtAgent],
            WaitingKind::Stopped { .. } => &[Act::StartAgain],
            WaitingKind::Paused => &[Act::Resume],
            WaitingKind::Harness { .. } => &[],
            WaitingKind::AfterMerge { .. } => &[Act::RunAfterMerge],
        }
    }

    pub fn builders_review(&self) -> Option<TaskId> {
        match &self.kind {
            WaitingKind::Stuck {
                why:
                    Stuck::GaveUp {
                        task,
                        builders: true,
                        ..
                    }
                    | Stuck::CannotSee { task, .. },
                ..
            } => Some(*task),
            _ => None,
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
        Waiting::sort_oldest_first(&mut out, |w| ((), w));
        out
    }

    fn held(&self, out: &mut Vec<Waiting>) {
        for a in self.held_actions() {
            let kind = match a.action.request {
                Request::Merge {
                    task: Some(task), ..
                } => WaitingKind::Merge {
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
        for key in self.promoting() {
            let Some(task) = key.task else { continue };
            let (Some(view), Some(rec)) = (self.merge_of(key), self.tasks.get(&task)) else {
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
                .filter(|m| m.message.route == Route::BuilderToLead)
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
        if let Some(since) = self.budget_spent {
            out.push(Waiting {
                kind: WaitingKind::Budget {
                    spent: self.spent,
                    limit: project.settings.budget,
                },
                since,
            });
        }
    }

    fn stuck(&self, out: &mut Vec<Waiting>) {
        let last = self.builder_last_wrote();
        let lead = self.project.as_ref().map(|p| p.lead);
        for a in self.agents.values() {
            let (AgentState::Waiting(AgentWaiting::ForRoom(why)), Some(since)) =
                (&a.state, self.room_wait_since.get(&a.id))
            else {
                continue;
            };
            let why = if RoomWait::of(why) == RoomWait::Setting {
                Stuck::NoRoom(why.clone())
            } else if self.room_wait_overdue.contains_key(&a.id) {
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
        for r in self.runs.values() {
            let (Some(task), Some(c), true) = (r.run.task, &r.cannot_see, r.is_open()) else {
                continue;
            };
            out.push(Waiting {
                kind: WaitingKind::Stuck {
                    agent: r.run.agent,
                    why: Stuck::CannotSee {
                        task,
                        run: r.run.id,
                        what: c.what.clone(),
                    },
                },
                since: c.at,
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
                        why: Stuck::ConnectionsFailed {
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
        if let Some(lead) = lead.and_then(|c| self.agents.get(&c))
            && !on_task(lead)
            && matches!(
                lead.state,
                AgentState::Idle | AgentState::Waiting(AgentWaiting::OnWaits)
            )
            && !lead.inbox.has_waking_item()
        {
            let unread: Vec<_> = self
                .messages
                .values()
                .filter(|m| {
                    m.message.route == Route::BuilderToLead
                        && m.answer == Answer::Read
                        && self.reminded.contains(&m.message.id)
                })
                .collect();
            if let Some(first) = unread.iter().map(|m| m.at).min() {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: lead.id,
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
        let live = a
            .leases
            .iter()
            .any(|d| self.leases.get(d).is_some_and(|r| r.state.is_live()));
        let retry_at = self.jobs().find_map(|j| match (&j.job.does, j.state) {
            (
                ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }),
                JobState::Scheduled { due, .. },
            ) if *agent == a.id => Some(due),
            _ => None,
        });
        ((crate::run::holds(run.counted) || retry_at.is_some()) && !run.tried_since && !live)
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

    pub fn room_wait_since(&self, agent: AgentId) -> Option<Timestamp> {
        self.room_wait_since.get(&agent).copied()
    }

    pub fn stuck_told(&self, manager: AgentId) -> Option<&crate::stuck::StuckTold> {
        self.stuck_told.get(&manager)
    }

    pub(super) fn note_waiting(&mut self, at: Timestamp, ch: &mut Ch) {
        let Some(project) = &self.project else {
            return;
        };
        let spent = crate::ledger::admits(project.settings.budget, self.spent).is_err();
        let before = self.budget_spent;
        self.budget_spent = match (spent, before) {
            (true, None) => Some(at),
            (true, Some(since)) => Some(since),
            (false, _) => None,
        };
        if self.budget_spent != before {
            ch.part(ProjectPart::Budget);
        }
        for a in self.agents.values() {
            if matches!(a.state, AgentState::Waiting(AgentWaiting::ForRoom(_))) {
                self.room_wait_since.entry(a.id).or_insert(at);
            } else {
                self.room_wait_since.remove(&a.id);
                self.room_wait_overdue.remove(&a.id);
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
                    Some(ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent })) => {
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
                        if let StuckWork::Room {
                            agent, held: false, ..
                        } = w
                        {
                            self.overdue(*agent, at);
                        }
                    }
                }
            }
            ProjectEvent::Lease { lease, event } => {
                let Some(d) = self.leases.get(lease) else {
                    return;
                };
                let agent = d.run.agent;
                let task = d.run.task.or_else(|| {
                    self.agents
                        .get(&agent)
                        .and_then(|a| a.open_tasks.last().copied())
                });
                match event {
                    LeaseEvent::Failed(f) if f.counts_against_harness() && f.blocks().is_none() => {
                        let (count, counted) = self
                            .failures_in_row
                            .get(&agent)
                            .map_or((0, 0), |r| (r.count, r.counted));
                        self.failures_in_row.insert(
                            agent,
                            FailureRun {
                                count: count + 1,
                                counted: counted
                                    + u32::from(crate::run::counts_toward_holding(event)),
                                since: at,
                                tried_since: false,
                                last: f.clone(),
                                task,
                            },
                        );
                    }
                    LeaseEvent::TurnEnded => {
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
            Some(AgentState::Waiting(AgentWaiting::ForRoom(_)))
        ) {
            self.room_wait_overdue.entry(agent).or_insert(at);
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
        self.waiting_on(&allowed)
    }

    pub fn waiting_on(&self, allowed: &std::collections::BTreeSet<HarnessId>) -> Vec<Waiting> {
        let mut listed = std::collections::BTreeSet::new();
        self.blocked()
            .filter(|(h, b)| allowed.contains(h) && (b.why != Blocked::KeyRefused || b.told))
            .filter(|(h, b)| {
                let account = self.harness(*h).map(crate::capacity::Account::of);
                !b.why.holds_the_login() || account.is_none_or(|a| listed.insert(a))
            })
            .map(|(harness, b)| Waiting {
                kind: WaitingKind::Harness {
                    harness,
                    why: b.why,
                    occurrence: b.occurrence,
                },
                since: b.since,
            })
            .collect()
    }
}
