//! What waits for the builder in one project, derived from its folded state: nothing here is
//! stored, so a log an earlier build wrote shows what waits in it too. Each kind leaves the list
//! by the rule on its variant, which is a fact of the log, never a mark the builder sets.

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
    /// A question the chief asked the builder, waited on or asked in words
    /// ([`ProjectState::open_questions`]). Leaves when the builder answers it.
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
    /// A harness a project allows is blocked in a way that needs the builder: its program or login
    /// is gone, or its key was refused for longer than the daemon's tries last. The daemon goes
    /// on trying it. Leaves when a try works, the builder gives a new credential, or no project
    /// allows it any more. The daemon's, not one project's: [`DaemonState::waiting`].
    Harness { harness: HarnessId, why: Blocked },
    /// The project's after-merge command did not pass on `commit`. Leaves when a run passes, or
    /// the builder clears the command.
    AfterMerge {
        commit: CommitId,
        outcome: AfterMergeOutcome,
    },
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
    /// It has waited for a driver past the deadline the daemon set for the wait, or long enough
    /// that the watchdog told its manager. Nothing is given up: its tasks stay in progress with
    /// it, and it starts by itself once a driver can be found. Not listed while it is listed as
    /// [`Stuck::NoDriver`]. Leaves when a driver is found.
    WaitedTooLong { why: Vec<Incompatible> },
    /// Its drivers failed three times running, so the daemon holds it, and what reached it is
    /// still unread, and nothing new has reached it since, which would have it try again. Its
    /// task, if it has one, stays with it: a driver failing is no fault of the work. `last` is
    /// the last failure, with the daemon's own words cleared of credential values, and `retry_at`
    /// when the daemon tries it again by itself. Not listed while a driver of its tries again.
    /// Leaves when a turn of its ends, or anything new reaches it.
    DriversFailed {
        failures: u32,
        task: Option<TaskId>,
        last: Failure,
        retry_at: Option<Timestamp>,
    },
    /// Its task was reported failed: by itself, or by the daemon when it took the set number of
    /// turns without reporting or waiting. Leaves when the
    /// delegator reviews the report, or for the builder's own task, when the builder writes to
    /// the chief after it.
    GaveUp {
        task: TaskId,
        failure: TaskFailure,
        /// The builder reviews it, as the chief's report on the builder's own task: the builder
        /// approves or cancels it from here.
        builders: bool,
    },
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
    WaitedTooLong(AgentId),
    DriversFailed(AgentId),
    NotInitialized(AgentId),
    Stopped(StopTarget),
    Paused,
    Harness(HarnessId),
    AfterMerge,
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
    /// Run the after-merge command again, on main as it is.
    RunAfterMerge,
    /// Cancel a report the builder reviews.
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
                Stuck::NotInitialized => Key::NotInitialized(*agent),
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
            // The daemon tries it again by itself, and the first try that works clears it: what
            // the builder does is outside x100, such as signing in again.
            WaitingKind::Harness { .. } => &[],
            WaitingKind::AfterMerge { .. } => &[Act::RunAfterMerge],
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
            // A reflection's failed report closes it in the same append: there is nothing to
            // review, and listing it would notify of an item gone a moment later.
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

    /// The failures that hold `a`, and when its retry job tries it again: three counted
    /// failures hold an agent, and so does a usage limit that came back before the reset its
    /// hold named, which only the orchestrator can tell: its retry job says it holds the agent.
    /// None while a driver of its tries again, or once something new has reached it.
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

    /// Since when `agent` has been held after its drivers kept failing, with what reached it
    /// still unread, as the list shows it under "drivers failed".
    pub fn held_since(&self, agent: AgentId) -> Option<Timestamp> {
        let a = self.agents.get(&agent)?;
        let unread = a.inbox.waiting().next().is_some();
        if !unread || a.state == AgentState::Retired || self.stop_holding(agent).is_some() {
            return None;
        }
        self.held_run(a).map(|(run, _)| run.since)
    }

    /// Since when `agent` has waited for a driver, while it does.
    pub fn driver_wait_since(&self, agent: AgentId) -> Option<Timestamp> {
        self.driver_wait_since.get(&agent).copied()
    }

    /// The last nudge about stuck work `manager` was given.
    pub fn stuck_told(&self, manager: AgentId) -> Option<&crate::stuck::StuckTold> {
        self.stuck_told.get(&manager)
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
                self.driver_wait_overdue.remove(&a.id);
            }
        }
    }
}

/// An agent's driver failures since a turn of its last ended, as the waiting list counts them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureRun {
    pub count: u32,
    /// Those that are not a usage limit, three of which hold the agent.
    pub counted: u32,
    /// When the last failed.
    pub since: Timestamp,
    /// Something new reached it after the last, which has it try again.
    pub tried_since: bool,
    pub last: Failure,
    /// The task the last failed driver was on, if any.
    pub task: Option<TaskId>,
}

impl ProjectState {
    /// Keeps which agents waited for a driver past its deadline and how many times running each
    /// one's drivers failed, from an event just applied.
    pub(super) fn waiting_after(&mut self, at: Timestamp, event: &ProjectEvent) {
        match event {
            // The deadline's firing is the mark: the wait goes on, and ends the mark when it ends.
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
                // Anything new is a reason to try again, as the orchestrator takes it. Word that a
                // turn of its own failed is not new.
                if let (AgentEvent::Delivered { what, .. }, Some(run)) =
                    (event, self.failures_in_row.get_mut(agent))
                    && !what.is_failure_notice()
                {
                    run.tried_since = true;
                }
                // A retired agent's failures end with it: one a revert brings back starts afresh.
                if matches!(event, AgentEvent::Retired) {
                    self.failures_in_row.remove(agent);
                }
                // The watchdog's nudge is what the manager was last told, and an agent it names
                // as waiting for a driver has waited too long.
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
                    // As the orchestrator counts: a blocked harness is not the driver failing, nor
                    // is a restart, and a spent login holds the agent only when its hold did not
                    // keep the pair out.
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
    /// `agent` has waited too long for a driver, if it still waits for one: listed until the
    /// wait ends.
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
    /// What waits for the builder outside any one project: each blocked harness that a project
    /// in `projects` allows, since it was blocked. A refused key is listed only once it outlasted
    /// the daemon's tries, since until then the next try most often gets past it.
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
        BudgetReached::Lab => Payer::Lab,
    }
}
