//! What waits for the builder in one project, derived from its folded state: nothing here is
//! stored, so a log an earlier build wrote shows what waits in it too. Each kind leaves the list
//! by the rule on its variant, which is a fact of the log, never a mark the builder sets.

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::action::{ActionState, Request};
use crate::agent::{AgentEvent, AgentState, Waiting as AgentWaiting};
use crate::control::StopTarget;
use crate::driver::{DriverEvent, DriverWait, FAILURES_BEFORE_GIVING_UP, Incompatible, Purpose};
use crate::event::ProjectEvent;
use crate::fold::records::ChatItem;
use crate::fold::{Answer, DaemonState};
use crate::harness::Blocked;
use crate::id::{ActionId, AgentId, HarnessId, MessageId, TaskId};
use crate::ledger::{BudgetReached, Budgets, Payer};
use crate::message::Route;
use crate::money::Money;
use crate::party::Party;
use crate::review::CheckOutcome;
use crate::task::{Outcome, TaskFailure, TaskState};
use crate::time::Timestamp;

/// One thing that waits for the builder, and since when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub kind: WaitingKind,
    pub since: Timestamp,
}

/// What waits, who or what it concerns, and by which rule it leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    /// An action the gate holds for the builder. Leaves when it is approved or denied.
    Held { action: ActionId, agent: AgentId },
    /// A merge waiting for the builder's review, as the project's setting of which merges wait
    /// says (R7): an accepted task's work on its way into a branch, the project's main branch
    /// above all. Leaves when it is approved or sent back.
    Merge {
        action: ActionId,
        task: TaskId,
        agent: AgentId,
    },
    /// A merge into main whose check command could not run or ran past its limit, so nothing is
    /// known of the work and the builder decides. Leaves when the check runs again, the task is
    /// sent back, or the merge is made again on a main that moved on.
    Check {
        task: TaskId,
        agent: AgentId,
        outcome: CheckOutcome,
    },
    /// A question the chief asked the builder and waits on. Leaves when the builder answers it, or
    /// writes to the chief after it.
    Question { message: MessageId },
    /// A budget that stops new turns. Leaves when it is raised past what was spent: by the
    /// builder, or a lead's by the chief within the project's total.
    Budget {
        budget: BudgetReached,
        spent: Money,
        limit: Money,
    },
    /// An agent whose work cannot go on without a decision.
    Stuck { agent: AgentId, why: Stuck },
    /// Work the builder stopped. Leaves when the builder starts it again.
    Stopped { target: StopTarget },
    /// The project is paused. Leaves when the builder resumes it.
    Paused,
    /// A harness a project allows failed for a reason only the builder can fix, and is kept out
    /// of every project. Leaves when the builder says to try it again, gives a new credential, or
    /// no project allows it any more. The daemon's, not one project's: [`DaemonState::waiting`].
    Harness { harness: HarnessId, why: Blocked },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stuck {
    /// It waits for a driver and only a setting can clear the wait ([`DriverWait::Setting`]):
    /// nothing it may run on is allowed, or nothing runs inside its effort range. Leaves when a
    /// driver is found, or when the wait would clear by itself or is another item's: a usage
    /// window, the machine's room, a cap, a cool-off or the round's end is queued work, and a
    /// budget or a blocked harness is listed as itself.
    NoDriver(Vec<Incompatible>),
    /// Its wait for a driver ran out, and what reached it is still unread in its inbox: the
    /// builder's message to the chief, a lead's to a worker. Its tasks were reported failed, each
    /// listed as given up. Leaves when a driver is found for it, or anything new reaches it.
    WaitRanOut { why: Vec<Incompatible> },
    /// Its drivers failed three times running, so the daemon stopped starting them, and what
    /// reached it is still unread, and nothing new has reached it since, which would have it try
    /// again. An agent on a task is not: its task is given up, and listed so. A reflection is not
    /// such a task: given up, it closes and is not listed. Leaves when a turn of its ends, or
    /// anything new reaches it.
    DriversFailed { failures: u32 },
    /// The daemon gave its task up for it: its drivers failed three times running, it took the
    /// set number of turns without reporting or waiting, or its wait for a driver ran out. Leaves
    /// when the delegator reviews the report, or for the builder's own task, when the builder
    /// writes to the chief after it.
    GaveUp { task: TaskId, failure: TaskFailure },
    /// The chief has nothing to do, or only a reflection, idle or waiting in it, which takes up
    /// nothing the builder asked for, and messages of the builder's it was reminded of are still
    /// neither answered nor taken up as work: it ran out of reminders. Leaves when it answers
    /// them or takes work up, or anything new reaches it. A log from before the reminders holds
    /// none, so its old messages are never brought up.
    Unanswered { messages: Vec<MessageId> },
    /// For the chief: the project has a team and was never initialized, as a project an earlier
    /// build made before `initialize_project` existed was left, so no lead or worker can join its
    /// team. Leaves when the chief initializes it.
    NotInitialized,
}

/// What tells two items apart across changes, so an item still waiting is the same item.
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
    WaitRanOut(AgentId),
    DriversFailed(AgentId),
    NotInitialized(AgentId),
    Stopped(StopTarget),
    Paused,
    Harness(HarnessId),
}

/// What the builder can do about an item, from the list itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Open the merge's diff, with its checks and evidence.
    Review,
    Approve,
    Deny,
    /// Send a merge back to its assignee, with what the builder said.
    SendBack,
    /// Run a check that could not run once more.
    CheckAgain,
    /// Write to the chief, in reply to the question where there is one.
    Answer,
    /// Open the Budget tab, where budgets are set.
    RaiseBudget,
    /// Open the agent it concerns.
    LookAtAgent,
    StartAgain,
    Resume,
    /// Let a blocked harness be tried again.
    TryAgain,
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
                Stuck::WaitRanOut { .. } => Key::WaitRanOut(*agent),
                Stuck::DriversFailed { .. } => Key::DriversFailed(*agent),
                Stuck::NotInitialized => Key::NotInitialized(*agent),
            },
            WaitingKind::Stopped { target } => Key::Stopped(*target),
            WaitingKind::Paused => Key::Paused,
            WaitingKind::Harness { harness, .. } => Key::Harness(*harness),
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
            WaitingKind::Stuck { .. } => &[Act::LookAtAgent],
            WaitingKind::Stopped { .. } => &[Act::StartAgain],
            WaitingKind::Paused => &[Act::Resume],
            WaitingKind::Harness { .. } => &[Act::TryAgain],
        }
    }

    /// The agent it concerns, if it concerns one.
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
    /// Everything in this project that waits for the builder, oldest first.
    pub fn waiting(&self) -> Vec<Waiting> {
        let mut out = Vec::new();
        if let Some(since) = self.paused_since() {
            out.push(Waiting {
                kind: WaitingKind::Paused,
                since,
            });
        }
        self.held(&mut out);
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

    /// The seq of the builder's last message in the chat, after which anything the chief asked
    /// before it counts as answered.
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
        let last = self.builder_last_wrote();
        for e in &self.chat {
            let ChatItem::Message(id) = e.item else {
                continue;
            };
            let Some(m) = self.messages.get(&id) else {
                continue;
            };
            let open = m.message.route == Route::CeoToBuilder && m.awaited && m.reply.is_none();
            if open && last.is_none_or(|l| l < e.seq) {
                out.push(Waiting {
                    kind: WaitingKind::Question { message: id },
                    since: m.at,
                });
            }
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
        if let Some(p) = &self.project
            && !p.is_initialized()
            && p.team.members().any(|(a, _)| a != p.ceo)
        {
            out.push(Waiting {
                kind: WaitingKind::Stuck {
                    agent: p.ceo,
                    why: Stuck::NotInitialized,
                },
                since: p.created,
            });
        }
        for a in self.agents.values() {
            if let AgentState::Waiting(AgentWaiting::ForDriver(why)) = &a.state
                && DriverWait::of(why) == DriverWait::Setting
                && let Some(since) = self.driver_wait_since.get(&a.id)
            {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: a.id,
                        why: Stuck::NoDriver(why.clone()),
                    },
                    since: *since,
                });
            }
        }
        for t in self.tasks.values() {
            let TaskState::InReview(assignment, report) = &t.state else {
                continue;
            };
            let Outcome::Failed(failure) = &report.outcome else {
                continue;
            };
            // A reflection's failed report closes it in the same append: there is nothing to
            // review, and listing it would notify of an item gone a moment later.
            if matches!(failure, TaskFailure::Assignee { .. })
                || self.reflection_of(t.task.id).is_some()
            {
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
                    },
                },
                since: reported.map_or(t.opened, |r| r.at),
            });
        }
        let gave_up: Vec<AgentId> = out
            .iter()
            .filter_map(|w| match w.kind {
                WaitingKind::Stuck {
                    agent,
                    why: Stuck::GaveUp { .. },
                } => Some(agent),
                _ => None,
            })
            .collect();
        // A reflection is the chief's own, so an agent holding only one is on no task, as the
        // reminders of an unanswered message take it.
        let on_task = |a: &crate::fold::AgentRecord| {
            a.open_tasks
                .iter()
                .any(|t| self.reflection_of(*t).is_none())
        };
        for a in self.agents.values() {
            let unread = a.inbox.waiting().next().is_some();
            if !unread || a.state == AgentState::Retired || self.stop_holding(a.id).is_some() {
                continue;
            }
            if let Some((since, why)) = self.driver_wait_ran_out.get(&a.id) {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: a.id,
                        why: Stuck::WaitRanOut { why: why.clone() },
                    },
                    since: *since,
                });
            }
            let live = a.drivers.iter().any(|d| {
                self.drivers
                    .get(d)
                    .is_some_and(|r| r.driver.purpose == Purpose::Work && r.state.is_live())
            });
            // An agent on a task has it given up after the same failures, in an append of its
            // own: listing it here first would notify of an item that is gone a moment later.
            if let Some(&(failures, since, tried_since)) = self.failures_in_row.get(&a.id)
                && failures >= FAILURES_BEFORE_GIVING_UP
                && !tried_since
                && !live
                && !gave_up.contains(&a.id)
                && !on_task(a)
            {
                out.push(Waiting {
                    kind: WaitingKind::Stuck {
                        agent: a.id,
                        why: Stuck::DriversFailed { failures },
                    },
                    since,
                });
            }
        }
        if let Some(ceo) = ceo.and_then(|c| self.agents.get(&c))
            && !on_task(ceo)
            // Idle, or waiting inside a reflection: a wait there is no work of the builder's.
            && matches!(
                ceo.state,
                AgentState::Idle | AgentState::Waiting(AgentWaiting::OnWaits)
            )
            && ceo.inbox.is_empty()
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

    /// Keeps since when each budget has stopped turns and each agent has waited for a driver, so
    /// the list can say. Run after every event that could change either.
    pub(super) fn note_waiting(&mut self, at: Timestamp, ch: &mut Ch) {
        let Some(project) = &self.project else {
            return;
        };
        let budgets = Budgets::in_force(&project.settings, &project.team);
        let mut lines = vec![BudgetReached::Project, BudgetReached::Lab];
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
        // A retired lead's line keeps its spend, and stops nothing the builder needs to change.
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
            }
        }
    }
}

impl ProjectState {
    /// Keeps which agents' waits for a driver ran out and how many times running each one's
    /// drivers failed, from the event about to be applied (`before`, read first) and after it.
    pub(super) fn waiting_before(
        &self,
        event: &ProjectEvent,
    ) -> Option<(AgentId, Vec<Incompatible>)> {
        let ProjectEvent::Agent {
            agent,
            event: AgentEvent::WentIdle,
        } = event
        else {
            return None;
        };
        match &self.agents.get(agent)?.state {
            AgentState::Waiting(AgentWaiting::ForDriver(why)) => Some((*agent, why.clone())),
            _ => None,
        }
    }

    pub(super) fn waiting_after(
        &mut self,
        at: Timestamp,
        event: &ProjectEvent,
        ran_out: Option<(AgentId, Vec<Incompatible>)>,
    ) {
        match event {
            ProjectEvent::Agent { agent, event } => {
                // Anything new is a reason to try again, as the orchestrator takes it.
                if let (AgentEvent::Delivered { .. }, Some(f)) =
                    (event, self.failures_in_row.get_mut(agent))
                {
                    f.2 = true;
                }
                // A retired agent's failures end with it: one a revert brings back starts afresh.
                if matches!(event, AgentEvent::Retired) {
                    self.failures_in_row.remove(agent);
                }
                if let Some((agent, why)) = ran_out {
                    self.driver_wait_ran_out.insert(agent, (at, why));
                } else if self
                    .agents
                    .get(agent)
                    .is_none_or(|a| a.state != AgentState::Idle)
                {
                    self.driver_wait_ran_out.remove(agent);
                }
            }
            ProjectEvent::DriverStarted(d) if d.purpose == Purpose::Work => {
                self.driver_wait_ran_out.remove(&d.agent);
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
                match event {
                    // As the orchestrator counts: a spent login or a blocked harness is not the
                    // driver failing, nor is a restart.
                    DriverEvent::Failed(f)
                        if f.counts_against_harness()
                            && !f.is_usage_limit()
                            && f.blocks().is_none() =>
                    {
                        let n = self.failures_in_row.entry(agent).or_insert((0, at, false));
                        *n = (n.0 + 1, at, false);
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

impl DaemonState {
    /// What waits for the builder outside any one project: each blocked harness that a project
    /// in `projects` allows, since it was blocked.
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
            .filter(|(h, _)| allowed.contains(h))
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
        BudgetReached::Lab => Payer::Lab,
    }
}
