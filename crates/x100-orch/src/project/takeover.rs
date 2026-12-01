//! What the loop keeps between a driver that ended mid-task and its agent's next: the handoff the
//! next starts in, the harnesses and models that failed on the task, and the count of failures in
//! a row that holds the agent for a while. A driver failing never gives the task up: nothing
//! about the work failed, and the agent keeps it.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use x100_core::agent::AgentState;
use x100_core::driver::{
    DriverState, EndReason, FAILURES_BEFORE_HOLDING, Failure, Handoff, HandoffCause, InFlight,
    StopReason, TakeoverCause,
};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{HarnessModel, ProviderFailure};
use x100_core::id::{AgentId, DriverId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::{Actor, Party};
use x100_core::time::Clock;

use super::{Loop, Slot};
use crate::ctx::Events;
use crate::driver::{self, Exit};
use crate::ids::new_id;
use crate::settle::deliver;
use crate::store::blocking;

/// The longest an agent whose drivers keep failing waits before it is tried again by itself.
const LONGEST_HOLD: Duration = Duration::from_secs(60 * 60);

/// An agent whose drivers failed three times running: no driver starts for it until its retry
/// job fires or something new reaches it.
pub(super) struct Hold {
    pub job: JobId,
}

/// An agent's driver failures since a turn of its last completed.
#[derive(Default)]
pub(super) struct Failing {
    failures: Vec<Failure>,
    /// Its delegator was told a driver of its could not start.
    told: bool,
    /// How long its next hold lasts: the daemon's cool-off at first, twice the last after that.
    next_hold: Option<Duration>,
}

impl Loop {
    /// A driver ended. If its agent is mid-task, its next driver takes the task over: the cause,
    /// and what was in flight, go in that driver's record. A failure is held against its harness
    /// and model for the task, and counts toward giving the task up.
    pub(super) async fn exited(
        &mut self,
        agent: AgentId,
        slot_task: Option<TaskId>,
        driver: DriverId,
        exit: Exit,
    ) {
        let slot = (agent, slot_task);
        let failed_at = self.failed_at.remove(&driver);
        let (cause, in_flight) = match &exit {
            Exit::Quiet => return,
            Exit::Refused => {
                self.refused.insert(agent);
                return;
            }
            Exit::Failed {
                failure, in_flight, ..
            } => {
                self.resumable.remove(&slot);
                (
                    HandoffCause::Takeover(TakeoverCause::Failed(failure.clone())),
                    in_flight.clone(),
                )
            }
            Exit::Stopped { why, in_flight } => {
                self.resumable.remove(&slot);
                (
                    HandoffCause::Takeover(TakeoverCause::Stopped(*why)),
                    in_flight.clone(),
                )
            }
            Exit::HandedOff(reason) => {
                self.resumable.remove(&slot);
                (HandoffCause::Planned(*reason), InFlight::Nothing)
            }
        };
        let ctx = Arc::clone(&self.ctx);
        let (task, of) = blocking(move || {
            ctx.store.log.with_state(|s| {
                let of = s.driver(driver).map(|d| HarnessModel {
                    harness: d.driver.harness,
                    model: d.driver.model.clone(),
                });
                (slot_task.or(s.current_task(agent).map(|t| t.task.id)), of)
            })
        })
        .await;
        // An agent with no task, such as the chief between the builder's requests, has no
        // handoff to make, but its failures still count, so a driver that fails at once is not
        // started again without end, and its next driver avoids what failed as a task's would.
        if task.is_some() {
            self.handoffs.insert(
                slot,
                Handoff {
                    replaces: driver,
                    cause,
                    in_flight,
                },
            );
        }
        if let Exit::Failed {
            failure,
            prompt,
            launched,
            ..
        } = exit
        {
            // A prompt longer than the model's window holds nothing and cools nothing off. The
            // next driver prefers a model with a larger window, or is given at most half as much.
            if failure.is_prompt_too_long()
                && let Some(window) = of.as_ref().and_then(|of| {
                    self.shared.daemon.with_state(|d| {
                        d.harness(of.harness)?
                            .models
                            .iter()
                            .find(|m| m.model == of.model)
                            .map(|m| m.context_window)
                    })
                })
            {
                let refused = driver::TooLong { window, prompt };
                let refused = match self.too_long.get(&agent) {
                    Some((on, before)) if *on == task => refused.tighter(*before),
                    _ => refused,
                };
                self.too_long.insert(agent, (task, refused));
            }
            // A spent login or a blocked harness is not the driver's failing: the router keeps it
            // out until it resets or the builder acts, and the attempts on a task are for
            // failures the work itself might cause. A blocked harness always stays out.
            if failure.blocks().is_some() {
                return;
            }
            // A usage limit is not counted while its hold keeps the pair out. If the pair is let
            // back in before the reset its last limit named, the hold did not take (a report of
            // the account's real usage replaced it), and the same limit again is counted and
            // avoided like any failure, so it cannot repeat without end.
            if let Failure::Error {
                provider: Some(ProviderFailure::UsageLimit { resets_at, .. }),
                ..
            } = &failure
            {
                let now = self.ctx.clock.now();
                let early = match (self.limited.get(&agent), &of) {
                    (Some((on, pair, until)), Some(of)) => {
                        *on == task && pair == of && until.is_some_and(|until| now < until)
                    }
                    _ => false,
                };
                if let Some(of) = &of {
                    self.limited.insert(agent, (task, of.clone(), *resets_at));
                }
                if !early {
                    return;
                }
            }
            if let Some(of) = of.filter(|_| failure.counts_against_harness()) {
                let entry = self
                    .failed_on
                    .entry(agent)
                    .or_insert((task, BTreeSet::new()));
                if entry.0 != task {
                    *entry = (task, BTreeSet::new());
                }
                entry.1.insert(of);
            }
            self.failed(agent, task, failed_at, failure, launched).await;
        }
    }

    /// After a restart: every task an agent was working on when the daemon stopped is taken over
    /// on a new driver, which is told its last one was ended by the restart, or by the builder's
    /// stop if that came first. Each slot's last driver counts: the chief's, and a lead's or a
    /// worker's on each task it holds, so an agent that runs a task at a time takes each up again
    /// in turn. The worktree is checkpointed as the driver left it.
    pub(super) async fn after_restart(&mut self) {
        let ctx = Arc::clone(&self.ctx);
        let restarted: Vec<(Slot, Handoff)> = blocking(move || {
            ctx.store.log.with_state(|s| {
                let mut out = Vec::new();
                for a in s.agents().filter(|a| a.state == AgentState::Working) {
                    let current = s.current_task(a.id).map(|t| t.task.id);
                    let hands_out = crate::branches::hands_out(s, a.id);
                    let mut last: HashMap<Option<TaskId>, &x100_core::fold::DriverRecord> =
                        HashMap::new();
                    for d in a.drivers.iter().filter_map(|d| s.driver(*d)) {
                        if d.driver.purpose != x100_core::driver::Purpose::Work {
                            continue;
                        }
                        // A driver an earlier build started for no task worked on the task its
                        // agent held, which now has a slot of its own.
                        let task = match d.driver.task {
                            None if !hands_out => current,
                            t => t,
                        };
                        last.insert(task, d);
                    }
                    for (task, d) in last {
                        let open = match task {
                            Some(t) => a.open_tasks.contains(&t),
                            None => current.is_some(),
                        };
                        let cause = match &d.state {
                            DriverState::Failed(Failure::DaemonRestarted) => {
                                TakeoverCause::Failed(Failure::DaemonRestarted)
                            }
                            DriverState::Ended(EndReason::Stopped(
                                why @ (StopReason::DaemonRestarted | StopReason::StoppedByBuilder),
                            )) => TakeoverCause::Stopped(*why),
                            _ => continue,
                        };
                        if !open {
                            continue;
                        }
                        let handoff = Handoff {
                            replaces: d.driver.id,
                            cause: HandoffCause::Takeover(cause),
                            in_flight: InFlight::Nothing,
                        };
                        out.push(((a.id, task), handoff));
                    }
                }
                out
            })
        })
        .await;
        for ((agent, task), handoff) in restarted {
            let ctx = Arc::clone(&self.ctx);
            let checkpointed = blocking(move || {
                let Some(commit) = driver::checkpoint(&ctx, agent, task) else {
                    return Ok(());
                };
                let event = ProjectEvent::Checkpointed { agent, commit };
                ctx.commit(|_, _| (vec![(Actor::Daemon, event)], ()))
            })
            .await;
            if let Err(e) = checkpointed {
                eprintln!("x100: the checkpoint of {agent} is not in the log: {e}");
            }
            self.handoffs.insert((agent, task), handoff);
        }
    }

    /// A driver of `agent` failed, which counts toward holding it. One that never started is told
    /// to the delegator of its task at once, the first time since a turn of its completed: the
    /// agent cannot mend what kept it from starting, and the delegator may hand the task to
    /// another, say more, or wait. Three in a row with no turn completed between hold the agent:
    /// no driver starts for it until something new reaches it or a backoff passes, the daemon's
    /// cool-off at first, doubled each time up to an hour, so a fault that mends by itself, or
    /// that someone mends, does not leave the work stopped. Its task stays with it.
    async fn failed(
        &mut self,
        agent: AgentId,
        task: Option<TaskId>,
        failed_at: Option<u64>,
        failure: Failure,
        launched: bool,
    ) {
        let run = self.failing.entry(agent).or_default();
        run.failures.push(failure.clone());
        let tell = !launched && !run.told;
        run.told |= tell;
        let count = run.failures.len() as u32;
        if tell {
            self.commit(move |s, clock| could_not_start(s, clock, agent, task, failure))
                .await;
        }
        if count < FAILURES_BEFORE_HOLDING {
            return;
        }
        // Something that reached it after this failure is a reason to try again, as it would
        // have been had the failure come in first.
        let newer = failed_at
            .zip(self.delivered.get(&agent))
            .is_some_and(|(failed, delivered)| *delivered > failed);
        if newer {
            return;
        }
        let first = (self.shared.settings)().cool_off;
        let run = self.failing.entry(agent).or_default();
        let wait = run.next_hold.unwrap_or(first);
        run.next_hold = Some((wait * 2).min(LONGEST_HOLD));
        // What failed before is no guide to what the retry may meet.
        self.failed_on.remove(&agent);
        let clock = Arc::clone(&self.ctx.clock);
        let job = new_id(&*clock, JobId::new);
        let at = clock.now() + wait.min(LONGEST_HOLD);
        self.release(agent).await;
        self.commit(move |_, _| {
            let retry = Job {
                id: job,
                when: Schedule::Once { at },
                does: ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }),
            };
            vec![(Actor::Daemon, ProjectEvent::JobScheduled(retry))]
        })
        .await;
        self.held.insert(agent, Hold { job });
    }

    /// Lets a held agent go before its retry job fires, which is called off.
    pub(super) async fn release(&mut self, agent: AgentId) {
        let Some(hold) = self.held.remove(&agent) else {
            return;
        };
        self.commit(move |s, _| {
            let scheduled = s
                .job(hold.job)
                .is_some_and(|j| matches!(j.state, x100_core::job::JobState::Scheduled { .. }));
            let cancel = JobEvent::Cancelled { by: Actor::Daemon };
            let event = ProjectEvent::Job {
                job: hold.job,
                event: cancel,
            };
            if scheduled {
                vec![(Actor::Daemon, event)]
            } else {
                Vec::new()
            }
        })
        .await;
    }
}

/// The word to the delegator of `agent`'s task that a driver for it could not start. Nothing for
/// an agent on no task, or one the builder gave it, whose list says so instead.
fn could_not_start(
    s: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    task: Option<TaskId>,
    failure: Failure,
) -> Events {
    let Some(task) = task.or_else(|| s.current_task(agent).map(|t| t.task.id)) else {
        return Vec::new();
    };
    let Some(Party::Agent(delegator)) = s
        .task(task)
        .and_then(|t| t.state.assignment())
        .map(|a| a.delegator)
    else {
        return Vec::new();
    };
    let retired = s
        .agent(delegator)
        .is_none_or(|d| d.state == x100_core::agent::AgentState::Retired);
    if delegator == agent || retired {
        return Vec::new();
    }
    let item = InboxItem::CouldNotStart {
        agent,
        task,
        failure,
    };
    vec![deliver(clock, delegator, item)]
}
