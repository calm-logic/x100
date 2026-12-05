//! How a driver ends, and what it leaves the next one, a planned handoff's last turn included.
//!
//! An end is recorded in this order, whatever caused it. The desk is closed to the driver first,
//! and every call it made before is carried out, so a call in flight takes effect once and is in
//! the log before anything is built from it. Then the end is recorded, which fences the driver
//! off: the log no longer shows it acting for its agent. Then its process is stopped, if it is not
//! already gone, and the worktree is checkpointed as it stands. What it was doing when it stopped
//! goes to the loop with how it ended, for the next driver's record and start pack.
//!
//! A planned handoff's last turn has no inbox items and a time limit on the agent's clock. If it
//! fails or runs out of time, the handoff becomes a takeover.

use std::sync::Arc;

use x100_core::agent::AgentState;
use x100_core::driver::{DriverEvent, Failure, InFlight, PlannedReason, StopReason};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::harness::{Blocked, HarnessModel, ProviderFailure};
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::JobEvent;
use x100_core::party::Actor;
use x100_core::time::Clock;
use x100_core::transcript::{Item, TurnEnd as Ended};
use x100_drivers::DriverControl;

use super::{Actor_, How, Turn};
use crate::ctx::{Events, ProjectCtx};
use crate::pack;
use crate::redact;
use crate::route;
use crate::store::blocking;
use crate::tools::Tool;
use crate::turns;

/// How a driver's life ended, as its task tells the project's loop.
#[derive(Debug, Clone)]
pub(crate) enum Exit {
    /// The router retired it, or the daemon is stopping: nothing is handed on.
    Quiet,
    /// It failed, which counts toward the three in a row.
    Failed {
        failure: Failure,
        in_flight: InFlight,
        /// What it had been given, which a refusal as too long halves for the next driver.
        prompt: super::Prompt,
        /// Its harness had started it. One that never started is its delegator's to hear of.
        launched: bool,
    },
    /// The builder replaced it, or stopped its work.
    Stopped {
        why: StopReason,
        in_flight: InFlight,
    },
    /// It handed its agent's task off after its last turn.
    HandedOff(PlannedReason),
    /// The log refused its start, decided on a state that changed before the start was written:
    /// nothing ran, so nothing failed or is handed on, and its agent is tried again once
    /// something of its changes.
    Refused,
}

impl Actor_ {
    /// The driver failed: the turn it was in is lost and its items wait for the next driver, and
    /// its agent is told how in the same append, with what it is to redo. A
    /// failure that looks like the provider's cools its harness and model off for every project,
    /// except a usage limit, which spends its login's window until it resets, and a refused key,
    /// which no wait cures and blocks the harness until the builder acts. Each is recorded before
    /// the driver's end, so the next driver is chosen knowing it. A failure in a planned
    /// handoff's last turn makes the handoff a takeover.
    pub(super) async fn fail(&mut self, failure: Failure) -> Exit {
        let failure = if self.handing_off.is_some() {
            Failure::LastTurnFailed
        } else {
            failure
        };
        // A failure carries what the program last wrote, which is the driver's own output.
        let mut failure =
            redact::value(&self.shared.redactor, &failure).unwrap_or(Failure::Error {
                detail: "the driver failed, and how could not be cleared of credential values"
                    .into(),
                provider: None,
            });
        if let (Some(why), Some(r)) = (failure.blocks(), &self.record) {
            if why == Blocked::KeyRefused && self.login.as_ref().is_some_and(|l| l.replaced()) {
                // It read a login file the builder's own program has since renamed a new one
                // over: the refusal was of the old file, which the next driver does not see.
                eprintln!(
                    "x100: driver {} was refused on a login file replaced since it started; the \
                     harness is not blocked, and its agent's next driver reads the current file",
                    self.driver
                );
            } else {
                let (shared, harness, driver) = (Arc::clone(&self.shared), r.harness, self.driver);
                blocking(move || route::block(&shared, harness, why, driver)).await;
            }
        } else if let (
            Failure::Error {
                provider: Some(why),
                ..
            },
            Some(r),
        ) = (&mut failure, &self.record)
        {
            let shared = Arc::clone(&self.shared);
            match why.clone() {
                ProviderFailure::UsageLimit {
                    said, resets_at, ..
                } => {
                    let of = HarnessModel {
                        harness: r.harness,
                        model: r.model.clone(),
                    };
                    let until =
                        blocking(move || route::limit_reached(&shared, of, said, resets_at)).await;
                    // The failure is recorded with the reset the router holds the account to,
                    // read from the words or the account's backoff, so its Log line says until
                    // when, and for how long and how many times in a row it backed off.
                    if let (
                        ProviderFailure::UsageLimit {
                            resets_at, backoff, ..
                        },
                        Some((until, held)),
                    ) = (why, until)
                    {
                        *resets_at = Some(until);
                        *backoff = held;
                    }
                }
                why => {
                    let of = HarnessModel {
                        harness: r.harness,
                        model: r.model.clone(),
                    };
                    blocking(move || route::cool_off(&shared, of, why)).await;
                }
            }
        }
        // A planned handoff's last turn holds no items, and the takeover tells the next driver.
        let mid_turn = self.turn.take().is_some();
        if mid_turn {
            let detail = format!("{failure:?}");
            self.transcript(Item::TurnEnded {
                how: Ended::Failed { detail },
            })
            .await;
        }
        let tell = (mid_turn && self.handing_off.is_none()).then(|| failure.clone());
        let in_flight = self
            .end(vec![DriverEvent::Failed(failure.clone())], tell)
            .await;
        self.checkpoint_now().await;
        Exit::Failed {
            failure,
            in_flight,
            prompt: self.prompt,
            launched: self.launched,
        }
    }

    /// Stops the driver for the builder or for the daemon's stopping. A process that ignores the
    /// polite end is sent SIGTERM and then SIGKILL by its supervisor, so this always returns.
    pub(super) async fn stopped(&mut self, how: How, control: &DriverControl) -> Exit {
        let mid_turn = self.turn.take().is_some();
        if mid_turn {
            self.transcript(Item::TurnEnded {
                how: Ended::Interrupted,
            })
            .await;
        }
        let event = match how {
            How::Builder => DriverEvent::Stopped(StopReason::ReplacedByBuilder),
            How::Halt => DriverEvent::Stopped(StopReason::StoppedByBuilder),
            How::TakenBack => DriverEvent::Stopped(StopReason::AccessTakenBack),
            How::Shutdown if mid_turn => DriverEvent::Failed(Failure::DaemonRestarted),
            How::Shutdown => DriverEvent::Stopped(StopReason::DaemonRestarted),
        };
        let in_flight = self.end(vec![event], None).await;
        control.stop().await;
        self.checkpoint_now().await;
        match how {
            How::Builder => Exit::Stopped {
                why: StopReason::ReplacedByBuilder,
                in_flight,
            },
            How::Halt => Exit::Stopped {
                why: StopReason::StoppedByBuilder,
                in_flight,
            },
            How::TakenBack => Exit::Stopped {
                why: StopReason::AccessTakenBack,
                in_flight,
            },
            How::Shutdown => Exit::Quiet,
        }
    }

    /// Gives a driver that is handing off its last turn, which has no inbox items: those wait for
    /// the next driver.
    pub(super) async fn last_turn(&mut self, control: &DriverControl, reason: PlannedReason) {
        let (agent, task) = (self.agent, self.task);
        let task = match task {
            Some(t) => Some(t),
            None => {
                self.read(move |s| s.current_task(agent).map(|t| t.task.id))
                    .await
            }
        };
        self.handing_off = Some((reason, self.ctx.clock.now()));
        // Its end is not judged for progress, so what it waited on is not counted.
        self.turn = Some(Turn {
            given: Vec::new(),
            waits_before: 0,
            last_text: None,
        });
        self.turns += 1;
        self.transcript(Item::TurnStarted).await;
        let text = pack::last_turn(reason, task);
        self.transcript(Item::Input {
            text: text.clone(),
            inbox: Vec::new(),
        })
        .await;
        let _ = control.turn(text).await;
    }

    pub(super) fn last_turn_overdue(&self) -> bool {
        let limit = (self.shared.settings)().last_turn_limit;
        self.handing_off
            .is_some_and(|(_, began)| self.ctx.clock.now().since(began) > limit)
    }

    /// The last turn of a planned handoff completed: the work is checkpointed and the driver
    /// ends, handed off. Its caller stops the process.
    pub(super) async fn last_turn_ended(&mut self, reason: PlannedReason) -> Result<Exit, String> {
        self.turn = None;
        self.transcript(Item::TurnEnded {
            how: Ended::Completed,
        })
        .await;
        self.shared.desk.close(self.driver).await;
        let (ctx, agent, driver, task) =
            (Arc::clone(&self.ctx), self.agent, self.driver, self.task);
        blocking(move || {
            let commit = checkpoint(&ctx, agent, task);
            ctx.commit(|s, _| (turns::last_turn_ended(s, agent, driver, commit), ()))
        })
        .await
        .map_err(|e| format!("the log refused the end of a last turn: {e}"))?;
        Ok(Exit::HandedOff(reason))
    }

    /// Closes the desk to the driver, then records its end and calls off its warm period, which
    /// has no driver left to end. A turn that failed, `tell`, is told to its agent in the same
    /// append. Returns what it was doing when it ended.
    pub(super) async fn end(
        &mut self,
        ending: Vec<DriverEvent>,
        tell: Option<Failure>,
    ) -> InFlight {
        let last = self.shared.desk.close(self.driver).await;
        let in_flight = in_flight(&self.open, last);
        self.open.clear();
        let (ctx, driver, agent, task) =
            (Arc::clone(&self.ctx), self.driver, self.agent, self.task);
        let ended = blocking(move || {
            ctx.commit(|s, clock| {
                let told =
                    tell.and_then(|failure| turn_failed(s, clock, agent, driver, task, failure));
                let mut events: Events = ending
                    .into_iter()
                    .map(|event| (Actor::Daemon, ProjectEvent::Driver { driver, event }))
                    .chain(told)
                    .collect();
                if let Some(job) = turns::warm_period_job(s, driver) {
                    let cancel = JobEvent::Cancelled { by: Actor::Daemon };
                    events.push((Actor::Daemon, ProjectEvent::Job { job, event: cancel }));
                }
                (events, ())
            })
        })
        .await;
        if let Err(e) = ended {
            eprintln!(
                "x100: the end of driver {} is not in the log: {e}",
                self.driver
            );
        }
        in_flight
    }

    /// The worktree as the driver left it, once it can change it no more.
    async fn checkpoint_now(&self) {
        let (ctx, agent, task) = (Arc::clone(&self.ctx), self.agent, self.task);
        let done = blocking(move || {
            let Some(commit) = checkpoint(&ctx, agent, task) else {
                return Ok(());
            };
            let event = ProjectEvent::Checkpointed { agent, commit };
            ctx.commit(|_, _| (vec![(Actor::Daemon, event)], ()))
        })
        .await;
        if let Err(e) = done {
            eprintln!("x100: the checkpoint of {agent} is not in the log: {e}");
        }
    }
}

/// The word to `agent` that the turn on `driver` failed, naming the items the turn held, which
/// the driver's end gives back to wait for its next turn. Nothing for a retired agent.
fn turn_failed(
    s: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    driver: DriverId,
    task: Option<TaskId>,
    failure: Failure,
) -> Option<(Actor, ProjectEvent)> {
    let a = s.agent(agent).filter(|a| a.state != AgentState::Retired)?;
    let redoing = a.inbox.held_by(driver).collect();
    let task = task.or_else(|| s.current_task(agent).map(|t| t.task.id));
    let item = InboxItem::TurnFailed {
        task,
        failure,
        redoing,
    };
    Some(crate::settle::deliver(clock, agent, item))
}

/// Commits the worktree the agent works in for `task`, or its own for none, to its hidden
/// checkpoint ref, if the project has code and the worktree is there. Blocks.
pub(crate) fn checkpoint(
    ctx: &ProjectCtx,
    agent: AgentId,
    task: Option<TaskId>,
) -> Option<CommitId> {
    let git = ctx.git()?;
    let dir = crate::branches::worktree_dir(&git, agent, task);
    if !dir.exists() {
        return None;
    }
    let name = task.map_or_else(|| agent.to_string(), |t| format!("{agent}-{t}"));
    git.checkpoint(&dir, &name)
        .inspect_err(|e| eprintln!("x100: could not checkpoint {agent}: {e}"))
        .ok()
}

/// What the driver was doing when it ended: the last tool call it began and had no result of. A
/// daemon tool call is named by its action if it reached the log, which the desk's close made
/// sure of; one that never reached the daemon took no effect, and nothing is in flight. Any other
/// tool call is a command whose outcome is unknown.
fn in_flight(open: &[super::Open], last: Option<(x100_core::id::ActionId, Tool)>) -> InFlight {
    let Some(call) = open.last() else {
        return InFlight::Nothing;
    };
    match super::daemon_tool(&call.name) {
        Some(tool) => match last {
            Some((action, t)) if t == tool => InFlight::ToolCall { action },
            _ => InFlight::Nothing,
        },
        None => InFlight::Command {
            command: command_of(&call.input),
        },
    }
}

/// The command a tool call ran, as its harness reported it.
fn command_of(input: &serde_json::Value) -> String {
    const LONGEST: usize = 400;
    let text = match input.get("command") {
        Some(serde_json::Value::String(c)) => c.clone(),
        Some(other) => other.to_string(),
        None => input.to_string(),
    };
    text.chars().take(LONGEST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use x100_core::{id::ActionId, transcript::Item};

    #[test]
    fn harness_environment_tools_are_scrubbed_in_transcripts_and_crash_records() {
        let id = ActionId::from_u128(9);
        for (harness, name) in [
            ("fake", "env_http"),
            ("Claude", "mcp__x100__env_http"),
            ("Codex", "mcp__x100__env_http"),
            ("Antigravity", "mcp_x100_env_http"),
        ] {
            let input = json!({"body":{"note":"private argument"}});
            let mut item = Item::ToolCall {
                call: "test".into(),
                name: name.into(),
                input: input.clone(),
            };
            super::super::scrub_environment_request(&mut item);
            assert!(
                !serde_json::to_string(&item)
                    .unwrap()
                    .contains("private argument"),
                "{harness}"
            );
            let open = [super::super::Open {
                id: "test".into(),
                name: name.into(),
                input,
            }];
            assert_eq!(
                in_flight(&open, Some((id, Tool::EnvHttp))),
                InFlight::ToolCall { action: id },
                "{harness}"
            );
            assert_eq!(in_flight(&open, None), InFlight::Nothing, "{harness}");
        }
    }
}
