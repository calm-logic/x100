use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::run::{Lease, LeaseStart, NextTask, NotResumed, OverShare, RetireReason};
use x100_core::time::Timestamp;
use x100_router::{Upkeep, Warm};

use crate::connection::{self, Cmd, How, Resume, Start};
use crate::ids::new_id;
use crate::route;
use crate::store::blocking;

use super::{Loop, Slot};

#[derive(Default)]
pub(super) struct Pool {
    pub(super) live: HashMap<Slot, Live>,
    pub(super) running: HashMap<Lease, Slot>,
    pub(super) resumable: HashMap<Slot, Resumable>,
}

pub(super) struct Live {
    pub(super) lease: Lease,
    pub(super) choice: x100_router::Choice,
    pub(super) cmds: mpsc::UnboundedSender<Cmd>,
    pub(super) state: LiveState,
    pub(super) carried: BTreeSet<TaskId>,
    pub(super) accepted: bool,
    pub(super) compacted: bool,
    pub(super) session: Option<String>,
    pub(super) session_dir: Option<std::path::PathBuf>,
    pub(super) warm_since: Option<Timestamp>,
    pub(super) warm_until: Option<Timestamp>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LiveState {
    Busy,
    Warm,
    Ending,
}

pub(super) struct Resumable {
    lease: Lease,
    choice: x100_router::Choice,
    session: String,
    dir: Option<std::path::PathBuf>,
    task: Option<TaskId>,
    expires_at: Timestamp,
    carried: BTreeSet<TaskId>,
    accepted: bool,
}

impl Resumable {
    pub(super) fn expired(&self, now: Timestamp) -> bool {
        now >= self.expires_at
    }

    pub(super) fn files_on_disk(&self) -> Option<std::path::PathBuf> {
        self.dir.clone().filter(|d| d.exists())
    }

    pub(super) fn restored(
        s: &ProjectState,
        rewound: &LeaseRecord,
        now: Timestamp,
    ) -> Option<Self> {
        let LeaseStart::Resumed { from } = rewound.grant.why else {
            return None;
        };
        let before = s.lease(from)?;
        let grant = &rewound.grant;
        Some(Resumable {
            lease: from,
            choice: x100_router::Choice {
                harness: grant.harness,
                model: grant.model.clone(),
                effort: grant.effort,
                machine: grant.machine,
                chosen: grant.chosen,
            },
            session: before.session.clone()?,
            dir: None,
            task: before.run.task,
            expires_at: now + x100_router::DEFAULT_WARM,
            carried: before.run.task.into_iter().collect(),
            accepted: false,
        })
    }
}

impl Live {
    pub(super) fn warm(&self) -> Warm {
        Warm {
            lease: self.lease,
            carried: self.carried.clone(),
            accepted: self.accepted,
            compacted: self.compacted,
        }
    }

    pub(super) fn resumable(&self, task: Option<TaskId>, now: Timestamp) -> Option<Resumable> {
        let (session, expires_at) = (self.session.clone()?, self.warm_until?);
        (now < expires_at).then(|| Resumable {
            lease: self.lease,
            choice: self.choice.clone(),
            session,
            dir: self.session_dir.clone(),
            task,
            expires_at,
            carried: self.carried.clone(),
            accepted: self.accepted,
        })
    }

    pub(super) fn stop(&mut self, how: How) -> Option<oneshot::Receiver<()>> {
        let (done, stopped) = oneshot::channel();
        self.cmds.send(Cmd::Stop(how, done)).ok()?;
        self.state = LiveState::Ending;
        Some(stopped)
    }
}

impl Loop {
    pub(super) fn idle(&mut self, slot: Slot, lease: Lease, until: Option<Timestamp>) {
        if let Some(l) = self
            .pool
            .live
            .get_mut(&slot)
            .filter(|l| l.lease == lease && l.state != LiveState::Ending)
        {
            l.state = LiveState::Warm;
            l.warm_since = Some(self.ctx.clock.now());
            if let Some(until) = until {
                l.warm_until = Some(until);
            }
            self.no_room.clear();
        }
    }

    pub(super) fn accepted(&mut self, task: TaskId) {
        for l in self.pool.live.values_mut() {
            if l.carried.contains(&task) {
                l.accepted = true;
            }
        }
    }

    pub(super) async fn end(&mut self, slot: Slot, why: RetireReason, over: Option<OverShare>) {
        let Some(live) = self.pool.live.remove(&slot) else {
            return;
        };
        let share = (self.shared.settings)().retire_at_context;
        let past = self.ctx.store.log.with_state(|s| {
            s.lease(live.lease)
                .and_then(|d| d.context)
                .is_some_and(|fill| fill.past(share))
        });
        let keep_session = !past
            && match why {
                RetireReason::SlotNeeded
                | RetireReason::SandboxChanged
                | RetireReason::AssignmentEnded => true,
                RetireReason::NextTask(next) => next != NextTask::Carried,
                _ => false,
            };
        match live
            .resumable(slot.1, self.ctx.clock.now())
            .filter(|_| keep_session)
        {
            Some(r) => {
                self.pool.resumable.insert(slot, r);
            }
            None => {
                self.pool.resumable.remove(&slot);
            }
        }
        let (ack, done) = oneshot::channel();
        if live.cmds.send(Cmd::End(why, over, ack)).is_ok() {
            let _ = done.await;
        }
        self.shared.fleet.release(live.lease);
    }

    pub(super) fn lru_warm_victim(&self, exclude: &[Slot], login_blocked: bool) -> Option<Slot> {
        let (lead, delegators) = self.ctx.store.log.with_state(|s| {
            let delegators: HashSet<AgentId> = s
                .agents()
                .filter(|a| s.delegates(a.id))
                .map(|a| a.id)
                .collect();
            (s.project().map(|p| p.lead), delegators)
        });
        let login_keeps_slots = self
            .shared
            .daemon
            .with_state(|d| d.settings().terminal_connections_per_login > 1);
        let spare_delegators = login_blocked
            && login_keeps_slots
            && exclude.iter().all(|s| !delegators.contains(&s.0));
        self.pool
            .live
            .iter()
            .filter(|(s, l)| !exclude.contains(s) && l.state == LiveState::Warm)
            .filter(|(s, _)| !(spare_delegators && delegators.contains(&s.0)))
            .min_by_key(|(s, l)| {
                let is_lead = lead == Some(s.0);
                (
                    is_lead,
                    l.warm_since.unwrap_or(Timestamp::from_millis(0)),
                    **s,
                )
            })
            .map(|(s, _)| *s)
    }

    pub(super) async fn sandbox_current(&self, slot: Slot) -> bool {
        let ctx = Arc::clone(&self.ctx);
        let wanted = blocking(move || ctx.sandbox_mounts()).await;
        self.shared.sandboxes.current(slot.0, slot.1, &wanted).await
    }

    pub(super) async fn take_back(&mut self) {
        let mut stopping = Vec::new();
        let mut slots: Vec<Slot> = self.pool.live.keys().copied().collect();
        slots.sort();
        for slot in slots {
            match self.pool.live.get_mut(&slot) {
                Some(live) if live.state != LiveState::Warm => {
                    if let Some(ended) = live.stop(How::TakenBack) {
                        stopping.push(ended);
                    }
                }
                Some(_) => self.end(slot, RetireReason::SandboxChanged, None).await,
                None => {}
            }
        }
        for ended in stopping {
            let _ = ended.await;
        }
        let ctx = Arc::clone(&self.ctx);
        let wanted = blocking(move || ctx.sandbox_mounts()).await;
        let ended = self
            .shared
            .sandboxes
            .destroy_stale(self.ctx.id, &wanted)
            .await;
        crate::processes_ended(&self.ctx, ended).await;
    }

    pub(super) async fn shutdown(&mut self) {
        self.scorers.abort_all();
        while self.scorers.join_next().await.is_some() {}
        self.measures.abort_all();
        self.cleaners.abort_all();
        let mut stopped = Vec::new();
        for live in self.pool.live.values() {
            let (done, rx) = oneshot::channel();
            if live.cmds.send(Cmd::Stop(How::Shutdown, done)).is_ok() {
                stopped.push(rx);
            }
        }
        for rx in stopped {
            let _ = rx.await;
        }
        while self.leases.join_next().await.is_some() {}
    }

    pub(super) async fn tidy(&mut self) {
        if self.shared.serial && self.pool.live.values().any(|l| l.state != LiveState::Warm) {
            return;
        }
        if !std::mem::take(&mut self.tidy) {
            return;
        }
        let mut slots: Vec<Slot> = self.pool.live.keys().copied().collect();
        slots.sort();
        for slot in slots {
            let Some(w) = self
                .pool
                .live
                .get(&slot)
                .filter(|l| l.state == LiveState::Warm)
                .map(Live::warm)
            else {
                continue;
            };
            let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
            if let Upkeep::End(why) = blocking(move || route::upkeep(&shared, &ctx, &w)).await {
                self.end(slot, why, None).await;
            }
        }
    }

    pub(super) async fn carry(
        &mut self,
        from: Slot,
        to: Slot,
        items: Vec<InboxItemId>,
        task: Option<TaskId>,
    ) -> bool {
        let Some(live) = self.pool.live.get(&from) else {
            return false;
        };
        let (old, choice) = (live.lease, live.choice.clone());
        let session = live.resumable(from.1, self.ctx.clock.now());
        let fresh = new_id(&*self.shared.clock, x100_core::id::RunId::new);
        let lease = self
            .ctx
            .store
            .log
            .with_state(|s| s.next_lease(to.0, task, fresh));
        if session.is_none() || !self.shared.fleet.hand_over(old, lease) {
            self.end(from, RetireReason::NextTask(NextTask::NoSession), None)
                .await;
            return false;
        }
        self.end(from, RetireReason::NextTask(NextTask::Carried), None)
            .await;
        self.pool.resumable.extend(session.map(|r| (to, r)));
        self.start(to, lease, choice, items, task);
        true
    }

    fn continued_slot(&self, slot: Slot, run: x100_core::id::RunId) -> Option<Slot> {
        if self.pool.resumable.contains_key(&slot) {
            return None;
        }
        self.ctx.store.log.with_state(|s| {
            let first = s.leases_of_run(run).all(|l| !l.receipts.accepted);
            let continued = s.run(run)?.run.continues.filter(|_| first)?;
            let earlier = s.run(continued)?;
            Some((
                earlier.run.agent,
                s.run_task(earlier.run.agent, earlier.run.task),
            ))
        })
    }

    fn take_continued_session(&mut self, slot: Slot, lease: Lease) {
        let from = self.continued_slot(slot, lease.run);
        if let Some(session) = from.and_then(|from| self.pool.resumable.remove(&from)) {
            self.pool.resumable.insert(slot, session);
        }
    }

    pub(super) fn resumes(&self, slot: Slot, now: Timestamp) -> Option<x100_router::Resumes> {
        let (agent, slot_task) = slot;
        let run = self
            .ctx
            .store
            .log
            .with_state(|s| s.open_run(agent, slot_task).map(|r| r.run.id))?;
        let from = self.continued_slot(slot, run)?;
        let kept = self.pool.resumable.get(&from).filter(|r| !r.expired(now))?;
        Some(x100_router::Resumes {
            harness: kept.choice.harness,
            model: kept.choice.model.clone(),
            machine: kept.choice.machine,
        })
    }

    pub(super) fn start(
        &mut self,
        slot: Slot,
        lease: Lease,
        choice: x100_router::Choice,
        items: Vec<InboxItemId>,
        task: Option<TaskId>,
    ) {
        let (agent, slot_task) = slot;
        let (cmds, rx) = mpsc::unbounded_channel();
        let handoff = self.handoffs.remove(&slot);
        let too_long = self
            .too_long
            .get(&agent)
            .filter(|(on, _)| *on == task)
            .map(|(_, t)| *t);
        let now = self.ctx.clock.now();
        self.take_continued_session(slot, lease);
        let can_resume = self.shared.daemon.with_state(|d| {
            d.harness(choice.harness)
                .is_some_and(|h| h.support.session_resume)
        });
        let kept = self
            .pool
            .resumable
            .remove(&slot)
            .filter(|r| handoff.is_none() && !r.expired(now));
        let (resumed, not_resumed) = match kept {
            None => (None, NotResumed::NoSession),
            Some(_) if !can_resume => (None, NotResumed::CannotResume),
            Some(r)
                if r.choice.harness == choice.harness
                    && r.choice.model == choice.model
                    && r.choice.machine == choice.machine =>
            {
                (Some(r), NotResumed::NoSession)
            }
            Some(r) => (
                None,
                NotResumed::OtherChoice {
                    session: r.choice.model,
                    chosen: choice.model.clone(),
                },
            ),
        };
        let (resume, mut carried, accepted) = match resumed {
            Some(r) => (
                Some(Resume {
                    from: r.lease,
                    session: r.session,
                    dir: r.dir,
                    task: r.task,
                }),
                r.carried,
                r.accepted,
            ),
            None => (None, BTreeSet::new(), false),
        };
        carried.extend(task);
        self.pool.running.insert(lease, slot);
        self.pool.live.insert(
            slot,
            Live {
                lease,
                choice: choice.clone(),
                cmds,
                state: LiveState::Busy,
                carried: carried.clone(),
                accepted,
                compacted: false,
                session: resume.as_ref().map(|r| r.session.clone()),
                session_dir: None,
                warm_since: None,
                warm_until: None,
            },
        );
        let start = Start {
            agent,
            lease,
            task: slot_task,
            run_task: task,
            choice,
            first: items,
            carried,
            handoff,
            resume,
            not_resumed,
            too_long,
        };
        self.leases.spawn(connection::run(
            Arc::clone(&self.shared),
            Arc::clone(&self.ctx),
            start,
            rx,
            self.msgs.clone(),
        ));
    }
}
