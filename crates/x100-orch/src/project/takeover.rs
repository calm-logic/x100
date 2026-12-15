use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::harness::{HarnessModel, ProviderFailure};
use x100_core::id::{AgentId, JobId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::{Actor, Party};
use x100_core::run::{
    self, EndReason, Failure, Handoff, HandoffCause, InFlight, Lease, LeaseEvent, LeaseStart,
    LeaseState, StopReason, TakeoverCause,
};
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey, TurnEnd};
use x100_core::time::Clock;

use super::pool::Resumable;
use super::{Loop, Slot};
use crate::connection::{self, Exit, Prose, Words};
use crate::ctx::{Events, ProjectCtx};
use crate::ids::new_id;
use crate::settle::deliver;
use crate::store::blocking;

const LAST_ROWS: usize = 1_000;
const LONGEST_HOLD: Duration = Duration::from_secs(60 * 60);

pub(super) struct Hold {
    pub job: JobId,
}

#[derive(Default)]
pub(super) struct Failing {
    failures: Vec<Failure>,
    told: bool,
    next_hold: Option<Duration>,
}

impl Loop {
    pub(super) async fn exited(
        &mut self,
        agent: AgentId,
        slot_task: Option<TaskId>,
        lease: Lease,
        exit: Exit,
    ) {
        let slot = (agent, slot_task);
        let failed_at = self.failed_at.remove(&lease);
        let (cause, in_flight) = match &exit {
            Exit::Quiet => return,
            Exit::Refused => {
                self.refused.insert(agent);
                return;
            }
            Exit::Failed {
                failure, in_flight, ..
            } => {
                self.pool.resumable.remove(&slot);
                (
                    HandoffCause::Takeover(TakeoverCause::Failed(failure.clone())),
                    in_flight.clone(),
                )
            }
            Exit::Stopped { why, in_flight } => {
                self.pool.resumable.remove(&slot);
                (
                    HandoffCause::Takeover(TakeoverCause::Stopped(*why)),
                    in_flight.clone(),
                )
            }
            Exit::HandedOff(reason) => {
                self.pool.resumable.remove(&slot);
                (HandoffCause::Planned(*reason), InFlight::Nothing)
            }
        };
        let ctx = Arc::clone(&self.ctx);
        let (task, of, accepted) = blocking(move || {
            ctx.store.log.with_state(|s| {
                let d = s.lease(lease);
                let of = d.map(|d| HarnessModel {
                    harness: d.grant.harness,
                    model: d.grant.model.clone(),
                });
                let accepted = d.is_some_and(|d| d.receipts.accepted);
                let task = slot_task.or(s.current_task(agent).map(|t| t.task.id));
                (task, of, accepted)
            })
        })
        .await;
        if task.is_some() {
            self.handoffs.insert(
                slot,
                Handoff {
                    replaces: lease,
                    cause,
                    in_flight,
                },
            );
        }
        if let Exit::Failed {
            failure, prompt, ..
        } = exit
        {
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
                let refused = connection::TooLong { window, prompt };
                let refused = match self.too_long.get(&agent) {
                    Some((on, before)) if *on == task => refused.tighter(*before),
                    _ => refused,
                };
                self.too_long.insert(agent, (task, refused));
            }
            if failure.blocks().is_some() {
                return;
            }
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
            self.failed(agent, task, failed_at, failure, accepted).await;
        }
    }

    pub(super) async fn restarted(&mut self) -> x100_store::Result<()> {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || {
            let last = last_block_of_the_lead(&ctx)?;
            ctx.commit_with_items(|s, clock| {
                let (events, items) = ended_by_restart(s, clock);
                let said = last.and_then(|(agent, run, words)| {
                    crate::turns::lead_said(s, clock, agent, run, words)
                });
                (said.into_iter().chain(events).collect(), items, ())
            })
        })
        .await?;
        let ctx = Arc::clone(&self.ctx);
        let (restarted, resumes) = blocking(move || {
            let now = ctx.clock.now();
            ctx.store.log.with_state(|s| {
                let mut out: Vec<(Slot, Handoff, Option<CommitId>)> = Vec::new();
                let mut resumes: Vec<(Slot, Resumable)> = Vec::new();
                for a in s.agents().filter(|a| a.state == AgentState::Working) {
                    let current = s.current_task(a.id).map(|t| t.task.id);
                    let hands_out = s.is_lead(a.id);
                    let mut last: HashMap<Option<TaskId>, &x100_core::fold::LeaseRecord> =
                        HashMap::new();
                    for d in a.leases.iter().filter_map(|d| s.lease(*d)) {
                        let task = match d.run.task {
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
                            LeaseState::Failed(Failure::DaemonRestarted) => {
                                TakeoverCause::Failed(Failure::DaemonRestarted)
                            }
                            LeaseState::Ended(EndReason::Stopped(
                                why @ (StopReason::DaemonRestarted | StopReason::StoppedByBuilder),
                            )) => TakeoverCause::Stopped(*why),
                            LeaseState::Ended(EndReason::Rewound) if open => {
                                match &d.grant.why {
                                    LeaseStart::Handoff(h) => {
                                        out.push(((a.id, task), h.clone(), None));
                                    }
                                    _ => resumes.extend(
                                        Resumable::restored(s, d, now).map(|r| ((a.id, task), r)),
                                    ),
                                }
                                continue;
                            }
                            _ => continue,
                        };
                        if !open {
                            continue;
                        }
                        let handoff = Handoff {
                            replaces: d.lease,
                            cause: HandoffCause::Takeover(cause),
                            in_flight: InFlight::Nothing,
                        };
                        let since = s.run(d.lease.run).and_then(|r| r.checkpoint.clone());
                        out.push(((a.id, task), handoff, since));
                    }
                }
                (out, resumes)
            })
        })
        .await;
        self.pool.resumable.extend(resumes);
        for ((agent, task), handoff, since) in restarted {
            let ctx = Arc::clone(&self.ctx);
            let run = handoff.replaces.run;
            let taken_over = matches!(handoff.cause, HandoffCause::Takeover(_));
            let checkpointed = blocking(move || {
                let changed = taken_over
                    .then(|| connection::checkpoint_since(&ctx, agent, (run, task), since.as_ref()))
                    .flatten();
                let Some(commit) = changed else {
                    return Ok(());
                };
                ctx.commit(|_, _| (vec![connection::checkpointed(run, commit)], ()))
            })
            .await;
            if let Err(e) = checkpointed {
                eprintln!("x100: the checkpoint of {agent} is not in the log: {e}");
            }
            self.handoffs.insert((agent, task), handoff);
        }
        Ok(())
    }

    async fn failed(
        &mut self,
        agent: AgentId,
        task: Option<TaskId>,
        failed_at: Option<u64>,
        failure: Failure,
        accepted: bool,
    ) {
        let run = self.failing.entry(agent).or_default();
        run.failures.push(failure.clone());
        let tell = !accepted && !run.told;
        run.told |= tell;
        let count = run.failures.len() as u32;
        if tell {
            self.commit(move |s, clock| could_not_start(s, clock, agent, task, failure))
                .await;
        }
        if !run::holds(count) {
            return;
        }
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
        self.failed_on.remove(&agent);
        let clock = Arc::clone(&self.ctx.clock);
        let job = new_id(&*clock, JobId::new);
        let at = clock.now() + wait.min(LONGEST_HOLD);
        self.release(agent).await;
        self.commit(move |_, _| {
            let retry = Job {
                id: job,
                when: Schedule::Once { at },
                does: ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }),
            };
            vec![(Actor::Daemon, ProjectEvent::JobScheduled(retry))]
        })
        .await;
        self.held.insert(agent, Hold { job });
    }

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

fn last_block_of_the_lead(
    ctx: &ProjectCtx,
) -> x100_store::Result<Option<(AgentId, RunId, Vec<Words>)>> {
    let working = ctx.store.log.with_state(|s| {
        s.live_leases()
            .find(|d| d.state == LeaseState::Running && s.is_lead(d.run.agent))
            .map(|d| (d.run.agent, d.lease, d.turns))
    });
    let Some((agent, lease, turn)) = working else {
        return Ok(None);
    };
    let rows = ctx.store.threads.read_agent_tail(agent, LAST_ROWS)?;
    let of_the_turn = rows
        .iter()
        .filter(|r| r.lease == Some(lease) && r.turn == Some(turn));
    let words = Prose::of(of_the_turn).last_block();
    Ok(Some((agent, lease.run, words)))
}

fn ended_by_restart(s: &ProjectState, clock: &dyn Clock) -> (Events, Vec<NewThreadItem>) {
    let mut events = Vec::new();
    let mut items = Vec::new();
    for d in s.live_leases() {
        let Some(event) = run::at_restart(&d.state, d.receipts) else {
            continue;
        };
        if d.state == LeaseState::Running {
            let how = match event {
                LeaseEvent::Rewound => TurnEnd::Interrupted,
                _ => TurnEnd::Failed {
                    detail: "the daemon restarted".into(),
                },
            };
            let mut ended = NewThreadItem::for_run(
                &ThreadKey::run(d.run.agent, d.lease.run),
                d.lease,
                d.lease.run,
                format!("x100:{}:restart:turn_end", d.lease),
                clock.now(),
                ItemBody::TurnEnded { how },
            );
            ended.task_id = d.task.or(d.run.task);
            ended.turn = (d.turns > 0).then_some(d.turns);
            items.push(ended);
        }
        let lease = d.lease;
        let (told, notes) = crate::turns::steers_unread(s, clock, lease);
        events.push((Actor::Daemon, ProjectEvent::Lease { lease, event }));
        events.extend(told);
        items.extend(notes);
    }
    (events, items)
}
