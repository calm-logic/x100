use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use x100_core::agent::AgentEvent;
use x100_core::codebase::BranchStatus;
use x100_core::driver::{DriverEvent, Handoff};
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessModel;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::job::{Job, ProjectJob};
use x100_core::objective::{RoundEvent, RoundNo, RoundState};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::{TaskEvent, Verdict};
use x100_core::time::Timestamp;
use x100_drivers::terminal::Size;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::driver::{self, Exit};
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
use pool::{Live, LiveState, Resumable};

pub(crate) enum Ctl {
    Stop {
        driver: DriverId,
        ack: oneshot::Sender<bool>,
    },
    Resize {
        driver: DriverId,
        size: Size,
        ack: oneshot::Sender<bool>,
    },
    Interrupt {
        agent: AgentId,
        task: Option<TaskId>,
        ack: oneshot::Sender<bool>,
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
    TurnHeld {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
    },
    Session {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
        session: String,
        dir: Option<std::path::PathBuf>,
    },
    TurnEnded {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
        after: crate::turns::After,
    },
    Compacted {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
    },
    Exited {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
        exit: Exit,
    },
}

type KeptDir = (AgentId, std::path::PathBuf, &'static str);

pub(super) type Slot = (AgentId, Option<TaskId>);

struct Loop {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    live: HashMap<Slot, Live>,
    running: HashMap<DriverId, Slot>,
    resumable: HashMap<Slot, Resumable>,
    no_driver: HashSet<AgentId>,
    refused: HashSet<AgentId>,
    room_wait: bool,
    held: HashMap<AgentId, takeover::Hold>,
    delivered: HashMap<AgentId, u64>,
    failed_at: HashMap<DriverId, u64>,
    failing: HashMap<AgentId, takeover::Failing>,
    handoffs: HashMap<Slot, Handoff>,
    failed_on: HashMap<AgentId, (Option<TaskId>, BTreeSet<HarnessModel>)>,
    too_long: HashMap<AgentId, (Option<TaskId>, driver::TooLong)>,
    limited: HashMap<AgentId, (Option<TaskId>, HarnessModel, Option<Timestamp>)>,
    tidy: bool,
    reviewed: HashSet<TaskId>,
    msgs: mpsc::UnboundedSender<Msg>,
    drivers: JoinSet<()>,
    changes: watch::Receiver<u64>,
    scoring: HashSet<RoundNo>,
    scorers: JoinSet<()>,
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
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (msgs, msgs_rx) = mpsc::unbounded_channel();
    let changes = shared.fleet.watch();
    let lp = Loop {
        shared,
        ctx,
        live: HashMap::new(),
        running: HashMap::new(),
        resumable: HashMap::new(),
        no_driver: HashSet::new(),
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
        drivers: JoinSet::new(),
        changes,
        scoring: HashSet::new(),
        scorers: JoinSet::new(),
        measuring: HashSet::new(),
        measures: JoinSet::new(),
        cleaners: JoinSet::new(),
        gate: Arc::default(),
        waiting_for_removal: HashSet::new(),
        kept: Arc::default(),
        after_merges: JoinSet::new(),
    };
    (ctl_tx, tokio::spawn(lp.run(events, ctl_rx, msgs_rx)))
}

impl Loop {
    async fn run(
        mut self,
        mut events: x100_store::Follow<ProjectEvent>,
        mut ctl: mpsc::UnboundedReceiver<Ctl>,
        mut msgs: mpsc::UnboundedReceiver<Msg>,
    ) {
        let limits = crate::watchdog::Limits::of(&(self.shared.settings)());
        self.commit(move |s, clock| {
            let mut events = settle::reconcile(s, clock);
            events.extend(crate::decide::unfinished(s, clock));
            events.extend(crate::reflect::schedule_job(s, clock));
            events.extend(crate::tools::promoted(s, clock));
            events.extend(crate::watchdog::armed(s, clock, limits));
            events
        })
        .await;
        self.adopt().await;
        self.after_restart().await;
        self.sweep().await;
        let ctx = Arc::clone(&self.ctx);
        let unscored = blocking(move || {
            ctx.store.log.with_state(|s| {
                s.latest_round()
                    .filter(|r| matches!(r.state, RoundState::Ended(_)))
                    .map(|r| r.round.number)
            })
        })
        .await;
        if let Some(round) = unscored {
            self.score(round);
        }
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
                    match &event.event {
                        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what, .. } } => {
                            self.no_driver.remove(agent);
                            self.refused.remove(agent);
                            if !what.is_failure_notice() {
                                self.delivered.insert(*agent, event.seq.0);
                                self.release(*agent).await;
                            }
                        }
                        ProjectEvent::Driver { driver, event: DriverEvent::Failed(_) } => {
                            self.failed_at.insert(*driver, event.seq.0);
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
                        ProjectEvent::Round { round, event: RoundEvent::Ended(_) } => {
                            self.score(*round);
                            self.no_driver.clear();
                        }
                        ProjectEvent::SettingChanged(SettingChange::ReflectEvery(_)) => {
                            self.commit(crate::reflect::schedule_job).await;
                        }
                        ProjectEvent::Resumed => self.merges(),
                        ProjectEvent::SettingChanged(SettingChange::Check(_)) => {
                            self.merges();
                            self.no_driver.clear();
                            self.tidy = true;
                        }
                        ProjectEvent::BranchUpdated {
                            status: Some(BranchStatus::Merged | BranchStatus::Discarded),
                            ..
                        }
                        | ProjectEvent::ProcessStopped { .. } => self.sweep().await,
                        other if could_help(other) => {
                            self.no_driver.clear();
                            self.refused.clear();
                            self.tidy = true;
                        }
                        _ => {}
                    }
                }
                Ok(()) = self.changes.changed() => self.no_driver.clear(),
                Some(msg) = msgs.recv() => match msg {
                    Msg::Session { agent, driver, task, session, dir } => {
                        if let Some(l) = self.live.get_mut(&(agent, task)).filter(|l| l.driver == driver) {
                            l.session = Some(session);
                            l.session_dir = dir;
                        }
                    }
                    Msg::TurnEnded { agent, driver, task, after } => {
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
                                self.idle(slot, driver, Some(until));
                            }
                            crate::turns::After::Retired => {
                                if self.live.get(&slot).is_some_and(|l| {
                                    l.driver == driver && l.state != LiveState::Ending
                                }) {
                                    self.live.remove(&slot);
                                }
                                self.resumable.remove(&slot);
                            }
                            crate::turns::After::HandOff(_) => {}
                        }
                    }
                    Msg::TurnHeld { agent, driver, task } => self.idle((agent, task), driver, None),
                    Msg::Compacted { agent, driver, task } => {
                        let slot = (agent, task);
                        if let Some(l) = self.live.get_mut(&slot).filter(|l| {
                            l.driver == driver && l.state != LiveState::Ending
                        }) {
                            l.accepted = false;
                            l.compacted = true;
                        }
                        self.idle(slot, driver, None);
                    }
                    Msg::Exited { agent, driver, task, exit } => {
                        if !matches!(exit, Exit::Refused) {
                            self.refused.remove(&agent);
                        }
                        let slot = (agent, task);
                        self.running.remove(&driver);
                        if self.live.get(&slot).is_some_and(|l| l.driver == driver) {
                            self.live.remove(&slot);
                        }
                        self.exited(agent, task, driver, exit).await;
                        if task.is_some() {
                            self.sweep().await;
                        }
                    }
                },
                Some(_) = self.drivers.join_next(), if !self.drivers.is_empty() => {}
                Some(_) = self.scorers.join_next(), if !self.scorers.is_empty() => {}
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
                        self.no_driver.clear();
                    }
                }
                Some(c) = ctl.recv() => match c {
                    Ctl::Stop { driver, ack } => self.stop(driver, ack),
                    Ctl::Resize { driver, size, ack } => self.resize(driver, size, ack),
                    Ctl::Interrupt { agent, task, ack } => self.interrupt(agent, task, ack),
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
                        let _ = ack.send(self.drivers.len());
                    }
                    Ctl::InFlight(ack) => {
                        let busy = self.live.values().filter(|l| l.state != LiveState::Warm);
                        let _ = ack.send(busy.count());
                    }
                    Ctl::Shutdown(ack) => {
                        self.shutdown().await;
                        let _ = ack.send(());
                        return;
                    }
                },
            }
            self.tidy().await;
            self.evaluate().await;
            self.publish_busy();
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
