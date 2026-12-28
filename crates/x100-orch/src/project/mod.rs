use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use x100_core::agent::AgentEvent;
use x100_core::codebase::BranchStatus;
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessModel;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, ProjectJob};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{Handoff, Lease, LeaseEvent};
use x100_core::task::{TaskEvent, Verdict};
use x100_core::time::Timestamp;
use x100_harness::terminal::Size;

use crate::Shared;
use crate::connection::{self, Exit};
use crate::ctx::ProjectCtx;
use crate::settle;
use crate::store::blocking;

mod builds;
mod control;
mod dispatch;
mod merges;
mod pool;
mod sweep;
mod takeover;

use dispatch::could_help;
use pool::{Live, LiveState, Pool};

pub(crate) enum Ctl {
    WaitReleased(Lease),
    Resize {
        lease: Lease,
        size: Size,
        ack: oneshot::Sender<bool>,
    },
    Interrupt {
        agent: AgentId,
        task: Option<TaskId>,
        ack: oneshot::Sender<bool>,
    },
    CaughtUp {
        lease: Lease,
        settled: bool,
        ack: oneshot::Sender<()>,
    },
    Halt {
        agents: Option<Vec<AgentId>>,
        ack: oneshot::Sender<()>,
    },
    Fired {
        job: Job<ProjectJob>,
        at: Timestamp,
        ack: oneshot::Sender<()>,
    },
    TakeBack(oneshot::Sender<()>),
    RunAfterMerge(oneshot::Sender<Result<x100_core::git::CommitId, String>>),
    Running(oneshot::Sender<usize>),
    InFlight(oneshot::Sender<usize>),
    Shutdown(oneshot::Sender<()>),
}

pub(crate) enum Msg {
    Session {
        agent: AgentId,
        lease: Lease,
        task: Option<TaskId>,
        session: String,
        dir: Option<std::path::PathBuf>,
    },
    TurnEnded {
        agent: AgentId,
        lease: Lease,
        task: Option<TaskId>,
        after: crate::turns::After,
    },
    Compacted {
        agent: AgentId,
        lease: Lease,
        task: Option<TaskId>,
    },
    Exited {
        agent: AgentId,
        lease: Lease,
        task: Option<TaskId>,
        exit: Exit,
    },
}

type KeptDir = (AgentId, std::path::PathBuf, &'static str);

pub(super) type Slot = (AgentId, Option<TaskId>);

struct Loop {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    pool: Pool,
    no_room: HashSet<AgentId>,
    refused: HashSet<AgentId>,
    room_wait: bool,
    held: HashMap<AgentId, takeover::Hold>,
    delivered: HashMap<AgentId, u64>,
    failed_at: HashMap<Lease, u64>,
    failing: HashMap<AgentId, takeover::Failing>,
    handoffs: HashMap<Slot, Handoff>,
    failed_on: HashMap<AgentId, (Option<TaskId>, BTreeSet<HarnessModel>)>,
    too_long: HashMap<AgentId, (Option<TaskId>, connection::TooLong)>,
    limited: HashMap<AgentId, (Option<TaskId>, HarnessModel, Option<Timestamp>)>,
    tidy: bool,
    reviewed: HashSet<TaskId>,
    msgs: mpsc::UnboundedSender<Msg>,
    leases: JoinSet<()>,
    changes: watch::Receiver<u64>,
    measuring: HashSet<AgentId>,
    measures: JoinSet<AgentId>,
    cleaners: JoinSet<()>,
    gate: Arc<crate::buildout::Gate>,
    waiting_for_removal: HashSet<AgentId>,
    kept: Arc<std::sync::Mutex<HashSet<KeptDir>>>,
    after_merges: JoinSet<()>,
}

pub(crate) fn spawn(
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
) -> (mpsc::UnboundedSender<Ctl>, JoinHandle<()>) {
    let (_, events) = ctx.store.log.snapshot_and_follow();
    let (_, daemon) = shared.daemon.snapshot_and_follow();
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (msgs, msgs_rx) = mpsc::unbounded_channel();
    let changes = shared.fleet.watch();
    let lp = Loop {
        shared,
        ctx,
        pool: Pool::default(),
        no_room: HashSet::new(),
        refused: HashSet::new(),
        room_wait: false,
        held: HashMap::new(),
        delivered: HashMap::new(),
        failed_at: HashMap::new(),
        failing: HashMap::new(),
        handoffs: HashMap::new(),
        failed_on: HashMap::new(),
        too_long: HashMap::new(),
        limited: HashMap::new(),
        reviewed: HashSet::new(),
        tidy: false,
        msgs,
        leases: JoinSet::new(),
        changes,
        measuring: HashSet::new(),
        measures: JoinSet::new(),
        cleaners: JoinSet::new(),
        gate: Arc::default(),
        waiting_for_removal: HashSet::new(),
        kept: Arc::default(),
        after_merges: JoinSet::new(),
    };
    (
        ctl_tx,
        tokio::spawn(lp.run(events, daemon, ctl_rx, msgs_rx)),
    )
}

impl Loop {
    async fn run(
        mut self,
        mut events: x100_store::Follow<ProjectEvent>,
        mut daemon: x100_store::Follow<x100_core::event::DaemonEvent>,
        mut ctl: mpsc::UnboundedReceiver<Ctl>,
        mut msgs: mpsc::UnboundedReceiver<Msg>,
    ) {
        if let Err(e) = self.restarted().await {
            eprintln!(
                "x100: project {} stops: it could not end the connections a restart ended: {e}",
                self.ctx.id
            );
            return;
        }
        let limits = crate::watchdog::Limits::of(&(self.shared.settings)());
        self.commit(move |s, clock| {
            let mut events = settle::reconcile(s, clock);
            events.extend(crate::decide::unfinished(s, clock));
            events.extend(crate::reflect::schedule_job(s, clock));
            events.extend(crate::watchdog::armed(s, clock, limits));
            events
        })
        .await;
        self.daemon_needs().await;
        self.adopt().await;
        self.sweep().await;
        self.merges();
        self.carry_after_merge(false);
        self.after_merge().await;
        self.evaluate().await;
        let mut cleanup = tokio::time::interval(
            self.shared
                .room_recheck
                .max(std::time::Duration::from_millis(1)),
        );
        cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else { return };
                    if matches!(&event.event, ProjectEvent::SettingChanged(SettingChange::Allow { .. })) {
                        self.daemon_needs().await;
                    }
                    match &event.event {
                        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what, .. } } => {
                            if matches!(what, InboxItem::Comment { .. } | InboxItem::Message { .. } | InboxItem::Stuck { .. }) {
                                self.inbox_changed(Some(*agent));
                            }
                            self.no_room.remove(agent);
                            self.refused.remove(agent);
                            if !what.is_failure_notice() {
                                self.delivered.insert(*agent, event.seq.0);
                                self.release(*agent).await;
                            }
                        }
                        ProjectEvent::Lease { lease, event: LeaseEvent::Failed(_) } => {
                            self.failed_at.insert(*lease, event.seq.0);
                        }
                        ProjectEvent::Task { task, event: TaskEvent::Reviewed(Verdict::Accept) } => {
                            if matches!(event.by, Actor::Agent(_)) {
                                self.reviewed.insert(*task);
                            }
                            self.sweep().await;
                        }
                        ProjectEvent::Task { task, event: TaskEvent::Merged { .. } } => {
                            if self.reviewed.remove(task) {
                                self.accepted(*task);
                            }
                            self.after_merge().await;
                            self.sweep().await;
                        }
                        ProjectEvent::Task {
                            event: TaskEvent::Cancelled { .. } | TaskEvent::Reviewed(Verdict::Discard { .. }),
                            ..
                        } => {
                            self.sweep().await;
                        }
                        ProjectEvent::AfterMergeFinished { .. }
                        | ProjectEvent::SettingChanged(SettingChange::AfterMerge(_)) => {
                            self.after_merge().await;
                        }
                        ProjectEvent::SettingChanged(SettingChange::ReflectEvery(_)) => {
                            self.commit(crate::reflect::schedule_job).await;
                        }
                        ProjectEvent::Resumed => {
                            self.inbox_changed(None);
                            self.merges();
                        }
                        ProjectEvent::SettingChanged(SettingChange::Check(_)) => {
                            self.merges();
                            self.no_room.clear();
                            self.tidy = true;
                        }
                        ProjectEvent::BranchUpdated {
                            status: Some(BranchStatus::Merged | BranchStatus::Discarded),
                            ..
                        }
                        | ProjectEvent::ProcessStopped { .. } => self.sweep().await,
                        other if could_help(other) => {
                            self.no_room.clear();
                            self.refused.clear();
                            self.tidy = true;
                        }
                        _ => {}
                    }
                }
                Ok(()) = self.changes.changed() => self.no_room.clear(),
                Some(_) = daemon.recv() => self.daemon_needs().await,
                Some(msg) = msgs.recv() => match msg {
                    Msg::Session { agent, lease, task, session, dir } => {
                        if let Some(l) = self.pool.live.get_mut(&(agent, task)).filter(|l| l.lease == lease) {
                            l.session = Some(session);
                            l.session_dir = dir;
                        }
                    }
                    Msg::TurnEnded { agent, lease, task, after } => {
                        self.measure_builds(agent);
                        self.failing.remove(&agent);
                        self.too_long.remove(&agent);
                        self.limited.remove(&agent);
                        if self.failed_on.get(&agent).is_some_and(|(on, _)| on.is_none()) {
                            self.failed_on.remove(&agent);
                        }
                        let slot = (agent, task);
                        match after {
                            crate::turns::After::Warm { until } => {
                                self.idle(slot, lease, Some(until));
                                if self.ctx.clock.now() >= until {
                                    self.end_warm_period(lease).await;
                                }
                            }
                            crate::turns::After::Retired => {
                                if self.pool.live.get(&slot).is_some_and(|l| {
                                    l.lease == lease && l.state != LiveState::Ending
                                }) {
                                    self.pool.live.remove(&slot);
                                }
                                self.pool.resumable.remove(&slot);
                            }
                            crate::turns::After::HandOff(_) => {}
                        }
                    }
                    Msg::Compacted { agent, lease, task } => {
                        let slot = (agent, task);
                        if let Some(l) = self.pool.live.get_mut(&slot).filter(|l| {
                            l.lease == lease && l.state != LiveState::Ending
                        }) {
                            l.accepted = false;
                            l.compacted = true;
                        }
                        self.idle(slot, lease, None);
                    }
                    Msg::Exited { agent, lease, task, exit } => {
                        if !matches!(exit, Exit::Refused) {
                            self.refused.remove(&agent);
                        }
                        let slot = (agent, task);
                        self.pool.running.remove(&lease);
                        if self.pool.live.get(&slot).is_some_and(|l| l.lease == lease) {
                            self.pool.live.remove(&slot);
                        }
                        self.exited(agent, task, lease, exit).await;
                        if task.is_some() {
                            self.sweep().await;
                        }
                    }
                },
                Some(_) = self.leases.join_next(), if !self.leases.is_empty() => {}
                Some(done) = self.measures.join_next(), if !self.measures.is_empty() => {
                    match done {
                        Ok(agent) => {
                            self.measuring.remove(&agent);
                        }
                        Err(_) => self.measuring.clear(),
                    }
                }
                Some(_) = self.cleaners.join_next(), if !self.cleaners.is_empty() => {}
                Some(_) = self.after_merges.join_next(), if !self.after_merges.is_empty() => {}
                _ = self.gate.released.notified(), if !self.waiting_for_removal.is_empty() => self.waiting_for_removal.clear(),
                _ = cleanup.tick() => {
                    self.clean_builds();
                    if std::mem::take(&mut self.room_wait) {
                        self.no_room.clear();
                    }
                }
                Some(c) = ctl.recv() => match c {
                    Ctl::Resize { lease, size, ack } => self.resize(lease, size, ack),
                    Ctl::Interrupt { agent, task, ack } => self.interrupt(agent, task, ack),
                    Ctl::WaitReleased(lease) => {
                        if let Some(live) = self.pool.live.values().find(|l| l.lease == lease && l.state == LiveState::Busy) {
                            let _ = live.cmds.send(connection::Cmd::Inbox);
                        }
                    }
                    Ctl::CaughtUp {
                        lease,
                        settled,
                        ack,
                    } => self.caught_up(lease, settled, ack),
                    Ctl::Halt { agents, ack } => self.halt(agents.as_deref(), ack),
                    Ctl::Fired { job, at, ack } => {
                        self.fired(job, at).await;
                        let _ = ack.send(());
                    }
                    Ctl::TakeBack(ack) => {
                        self.take_back().await;
                        let _ = ack.send(());
                    }
                    Ctl::RunAfterMerge(ack) => {
                        let _ = ack.send(self.run_after_merge().await);
                    }
                    Ctl::Running(ack) => {
                        let _ = ack.send(self.leases.len());
                    }
                    Ctl::InFlight(ack) => {
                        let busy = self.pool.live.values().filter(|l| l.state != LiveState::Warm);
                        let _ = ack.send(busy.count());
                    }
                    Ctl::Shutdown(ack) => {
                        self.shutdown().await;
                        let _ = ack.send(());
                        return;
                    }
                },
            }
            self.release_paused().await;
            self.tidy().await;
            self.evaluate().await;
            self.publish_busy();
        }
    }

    async fn daemon_needs(&self) {
        let allowed = self.ctx.store.log.with_state(|s| {
            s.project()
                .map(|p| p.settings.allowed.clone())
                .unwrap_or_default()
        });
        let needs = self.shared.daemon.with_state(|d| d.waiting_on(&allowed));
        let ctx = Arc::clone(&self.ctx);
        if let Err(e) = blocking(move || ctx.store.log.set_outside_needs(needs)).await {
            eprintln!(
                "x100: project {} could not record what the daemon needs of the builder: {e}",
                self.ctx.id
            );
        }
    }

    async fn commit(
        &self,
        decide: impl FnOnce(
            &x100_core::fold::ProjectState,
            &dyn x100_core::time::Clock,
        ) -> crate::ctx::Events
        + Send
        + 'static,
    ) {
        let ctx = Arc::clone(&self.ctx);
        if let Err(e) = blocking(move || ctx.commit(|s, c| (decide(s, c), ()))).await {
            eprintln!(
                "x100: project {} could not record a decision: {e}",
                self.ctx.id
            );
        }
    }
}
