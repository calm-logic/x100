//! What the loop keeps between a driver that ended mid-task and its agent's next: the handoff the
//! next starts in, the harnesses and models that failed on the task, and the count of failures in
//! a row that gives the task up.

use std::collections::BTreeSet;
use std::sync::Arc;

use x100_core::agent::AgentState;
use x100_core::driver::{
    DriverState, EndReason, FAILURES_BEFORE_GIVING_UP, Failure, Handoff, HandoffCause, InFlight,
    StopReason, TakeoverCause,
};
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessModel;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::party::Actor;
use x100_core::task::TaskFailure;

use super::Loop;
use crate::driver::{self, Exit};
use crate::store::blocking;
use crate::tools;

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
            Exit::Failed { failure, in_flight } => {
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
        let (task, of, acted) = blocking(move || {
            ctx.store.log.with_state(|s| {
                let of = s.driver(driver).map(|d| HarnessModel {
                    harness: d.driver.harness,
                    model: d.driver.model.clone(),
                });
                // The task this driver acted for. An agent's last-opened task is not always its
                // driver's: a reflection can be the driver's while the builder's task is open too.
                let acted = s.driver(driver).and_then(|d| d.task);
                (s.current_task(agent).map(|t| t.task.id), of, acted)
            })
        })
        .await;
        // An agent with no task, such as the chief between the builder's requests, has no
        // handoff to make, but its failures still count, so a driver that fails at once is not
        // started again without end, and its next driver avoids what failed as a task's would.
        if task.is_some() {
            self.handoffs.insert(
                agent,
                Handoff {
                    replaces: driver,
                    cause,
                    in_flight,
                },
            );
        }
        if let Exit::Failed { failure, .. } = exit {
            // A spent login or a blocked harness is not the driver's failing: the router keeps it
            // out until it resets or the builder acts, and the attempts on a task are for
            // failures the work itself might cause.
            if failure.is_usage_limit() || failure.blocks().is_some() {
                return;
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
            self.failed(agent, acted, failed_at, failure).await;
        }
    }

    /// After a restart: every agent that was working when the daemon stopped is taken over on a
    /// new driver, which is told its last one was ended by the restart, or by the builder's stop
    /// if that came first. The worktree is checkpointed as the driver left it.
    pub(super) async fn after_restart(&mut self) {
        let ctx = Arc::clone(&self.ctx);
        let restarted: Vec<(AgentId, Handoff)> = blocking(move || {
            ctx.store.log.with_state(|s| {
                s.agents()
                    .filter(|a| a.state == AgentState::Working && s.current_task(a.id).is_some())
                    .filter_map(|a| {
                        let last = a.drivers.iter().rev().find_map(|d| {
                            s.driver(*d)
                                .filter(|r| r.driver.purpose == x100_core::driver::Purpose::Work)
                        })?;
                        let cause = match &last.state {
                            DriverState::Failed(Failure::DaemonRestarted) => {
                                TakeoverCause::Failed(Failure::DaemonRestarted)
                            }
                            DriverState::Ended(EndReason::Stopped(
                                why @ (StopReason::DaemonRestarted | StopReason::StoppedByBuilder),
                            )) => TakeoverCause::Stopped(*why),
                            _ => return None,
                        };
                        let handoff = Handoff {
                            replaces: last.driver.id,
                            cause: HandoffCause::Takeover(cause),
                            in_flight: InFlight::Nothing,
                        };
                        Some((a.id, handoff))
                    })
                    .collect()
            })
        })
        .await;
        for (agent, handoff) in restarted {
            let ctx = Arc::clone(&self.ctx);
            let checkpointed = blocking(move || {
                let Some(commit) = driver::checkpoint(&ctx, agent) else {
                    return Ok(());
                };
                let event = ProjectEvent::Checkpointed { agent, commit };
                ctx.commit(|_, _| (vec![(Actor::Daemon, event)], ()))
            })
            .await;
            if let Err(e) = checkpointed {
                eprintln!("x100: the checkpoint of {agent} is not in the log: {e}");
            }
            self.handoffs.insert(agent, handoff);
        }
    }

    /// Three failures in a row with no turn completed between: the agent stops trying until
    /// something new reaches it, and its task, if it has one, is reported failed to its delegator,
    /// with each failure.
    async fn failed(
        &mut self,
        agent: AgentId,
        acted: Option<TaskId>,
        failed_at: Option<u64>,
        failure: Failure,
    ) {
        let failures = self.failures.entry(agent).or_default();
        failures.push(failure);
        if (failures.len() as u32) < FAILURES_BEFORE_GIVING_UP {
            return;
        }
        // Something that reached it after this failure is a reason to try again, as it would
        // have been had the failure come in first.
        let newer = failed_at
            .zip(self.delivered.get(&agent))
            .is_some_and(|(failed, delivered)| *delivered > failed);
        let failures = self.failures.remove(&agent).unwrap_or_default();
        if !newer {
            self.gave_up.insert(agent);
        }
        self.handoffs.remove(&agent);
        self.failed_on.remove(&agent);
        self.commit(move |s, clock| {
            // The task the failing driver acted for, while it is still open: a reflection's failure
            // ends the reflection, not the builder's task opened after it. Otherwise the agent's
            // current task, as before.
            let open = |t: &TaskId| s.agent(agent).is_some_and(|a| a.open_tasks.contains(t));
            let Some(task) = acted
                .filter(open)
                .or_else(|| s.current_task(agent).map(|t| t.task.id))
            else {
                return Vec::new();
            };
            let summary = format!("Its drivers failed {} times in a row.", failures.len());
            tools::report_failed(
                s,
                clock,
                task,
                TaskFailure::DriverFailures(failures),
                summary,
            )
        })
        .await;
    }
}
