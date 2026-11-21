//! One project's turn loop: it watches the project's log and decides, for every agent, whether
//! its waiting inbox items go to its warm driver or need a new one. It is the only place that
//! decides, so a driver is never given two turns at once and an agent never has two drivers.
//!
//! Every turn is put to the router first, a further turn on a warm driver included, so a budget
//! that is reached stops the next turn and a warm driver that no longer fits gives way. Between
//! turns the router also says whether a warm driver is kept, compacted or ended. An agent no
//! driver fits waits for one until something that could help happens: a setting, a range, a
//! budget, a cool-off ending, a usage window resetting, room freeing on the machine. One that
//! waits for free memory or disk is also tried again every little while, since room can free
//! by itself.
//!
//! Agents queued for capacity are tried first when anything frees, in the order of their
//! [`x100_router::Rank`]: work in flight, then the chief, the leads and the workers, then what is
//! marked urgent, then the project's work before the lab's, and the longest waiting first. Room is
//! taken one start at a time, so a reset that frees a window starts queued work in that order up
//! to the caps, not all at once.
//!
//! It also takes what the job clock fires, ends a warm driver when its warm period is over, and
//! gives a task up for its agent when its drivers fail three times in a row.
//!
//! When a driver ends while its agent is mid-task, it is told how: failed, replaced by the
//! builder, or handed off. The agent's next driver is started as that handoff, with the old
//! driver's id, the cause and what was in flight, and for a failure it avoids the harness and
//! model that failed on the task. After a restart, the log says which agents were working when the
//! daemon stopped, and each is taken over the same way.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::driver::{DriverEvent, Failure, Handoff, Incompatible, Purpose, RetireReason};
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessModel;
use x100_core::id::{AgentId, DriverId, InboxItemId, TaskId};
use x100_core::job::{Job, ProjectJob, ProjectRoutine};
use x100_core::objective::{RoundEvent, RoundNo, RoundState};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::{TaskEvent, Verdict};
use x100_core::time::Timestamp;
use x100_drivers::terminal::Size;
use x100_router::{Need, Upkeep, Warm};

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::driver::{self, Cmd, Exit, How, Start};
use crate::route::{self, Planned};
use crate::store::blocking;
use crate::{jobs, settle};

mod takeover;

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
    /// The builder stopped work: the drivers of these agents, or of every agent for `None`, end
    /// now, a turn in progress with them. Acknowledged once every one has ended.
    Halt {
        agents: Option<Vec<AgentId>>,
        ack: oneshot::Sender<()>,
    },
    /// A job the clock fired, whose `Fired` event is in the log. Acknowledged once the reaction is.
    Fired {
        job: Job<ProjectJob>,
        at: Timestamp,
        ack: oneshot::Sender<()>,
    },
    /// The builder took a grant back, which is in the log. Acknowledged once no driver or
    /// sandbox of the project shows it.
    TakeBack(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

/// What a driver's task tells the loop.
pub(crate) enum Msg {
    TurnEnded {
        agent: AgentId,
        driver: DriverId,
        after: crate::turns::After,
    },
    /// A compaction finished and the driver is warm again.
    Compacted { agent: AgentId, driver: DriverId },
    Exited {
        agent: AgentId,
        driver: DriverId,
        exit: Exit,
    },
}

struct Live {
    driver: DriverId,
    cmds: mpsc::UnboundedSender<Cmd>,
    /// A turn or a compaction is running or about to start.
    busy: bool,
    /// Every task it has had a turn on.
    carried: BTreeSet<TaskId>,
    /// A task it carried was accepted since it last compacted.
    accepted: bool,
}

impl Live {
    fn warm(&self) -> Warm {
        Warm {
            driver: self.driver,
            carried: self.carried.clone(),
            accepted: self.accepted,
        }
    }
}

struct Loop {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    live: HashMap<AgentId, Live>,
    /// Agents no driver fits, until something that could help happens or something new reaches
    /// them.
    no_driver: HashSet<AgentId>,
    /// An agent waits for free memory or disk, so the loop tries again after the daemon's
    /// recheck interval.
    room_wait: bool,
    /// Agents whose drivers failed three times running, until something new reaches them. It
    /// keeps a driver that fails at once from being started again without end.
    gave_up: HashSet<AgentId>,
    /// Where in the log each agent was last given something, and each driver failed: a driver's
    /// end reaches the loop on its own channel, after events logged later than it, and what came
    /// after the failure is still something new.
    delivered: HashMap<AgentId, u64>,
    failed_at: HashMap<DriverId, u64>,
    /// Each agent's driver failures since its last completed turn.
    failures: HashMap<AgentId, Vec<Failure>>,
    /// The handoff each agent's next driver starts in, from the driver that ended mid-task.
    handoffs: HashMap<AgentId, Handoff>,
    /// The task each agent's drivers last failed on, and the harnesses and models that failed.
    failed_on: HashMap<AgentId, (TaskId, BTreeSet<HarnessModel>)>,
    /// A change to the project's settings or team since warm drivers were last put to the router.
    /// A driver is put to it as its turn ends, in the same append, and otherwise only after such
    /// a change, so what the orchestrator does stays tied to what the log shows.
    tidy: bool,
    /// Tasks an agent accepted whose merge has not finished. The builder's tasks are accepted as
    /// the CEO reports them, so the CEO's driver is not compacted for those.
    reviewed: HashSet<TaskId>,
    msgs: mpsc::UnboundedSender<Msg>,
    /// Every driver's task, the ended ones until they are reaped. A task still runs its last
    /// lines after its driver has ended, so shutdown waits on these, not on the drivers.
    drivers: JoinSet<()>,
    /// Room freed on the machine, or a change in the daemon's log that could help.
    changes: watch::Receiver<u64>,
    /// Rounds whose eval this loop has started, and the evals under way.
    scoring: HashSet<RoundNo>,
    scorers: JoinSet<()>,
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
        no_driver: HashSet::new(),
        room_wait: false,
        gave_up: HashSet::new(),
        delivered: HashMap::new(),
        failed_at: HashMap::new(),
        failures: HashMap::new(),
        handoffs: HashMap::new(),
        failed_on: HashMap::new(),
        reviewed: HashSet::new(),
        tidy: false,
        msgs,
        drivers: JoinSet::new(),
        changes,
        scoring: HashSet::new(),
        scorers: JoinSet::new(),
    };
    (ctl_tx, tokio::spawn(lp.run(events, ctl_rx, msgs_rx)))
}

/// Whether `event` could let an agent waiting for a driver find one.
fn could_help(event: &ProjectEvent) -> bool {
    match event {
        ProjectEvent::SettingChanged(_) => true,
        ProjectEvent::Agent { event, .. } => matches!(
            event,
            AgentEvent::EffortSet(_)
                | AgentEvent::BudgetSet(_)
                | AgentEvent::Promoted { .. }
                | AgentEvent::Moved { .. }
        ),
        ProjectEvent::Task {
            event: TaskEvent::EffortChanged(_),
            ..
        } => true,
        // A round that opens, is scored or goes lets turns start again.
        ProjectEvent::RoundOpened(_)
        | ProjectEvent::Round { .. }
        | ProjectEvent::ObjectiveSet { .. }
        | ProjectEvent::ObjectiveCleared => true,
        _ => false,
    }
}

impl Loop {
    async fn run(
        mut self,
        mut events: x100_store::Follow<ProjectEvent>,
        mut ctl: mpsc::UnboundedReceiver<Ctl>,
        mut msgs: mpsc::UnboundedReceiver<Msg>,
    ) {
        // Waits whose end a stopped daemon wrote but did not act on, and approvals it did not
        // carry out.
        self.commit(|s, clock| {
            let mut events = settle::reconcile(s, clock);
            events.extend(crate::decide::unfinished(s, clock));
            events.extend(crate::lab::unfinished(s));
            events.extend(crate::reflect::schedule_job(s, clock));
            events
        })
        .await;
        self.after_restart().await;
        // A round that ended before a restart and was not scored is scored now.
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
        // Merges a stopped daemon left underway are carried on from where each stands.
        self.merges();
        self.evaluate().await;
        loop {
            tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else { return };
                    match &event.event {
                        ProjectEvent::Agent { agent, event: AgentEvent::Delivered { .. } } => {
                            self.delivered.insert(*agent, event.seq.0);
                            self.no_driver.remove(agent);
                            self.gave_up.remove(agent);
                        }
                        ProjectEvent::Driver { driver, event: DriverEvent::Failed(_) } => {
                            self.failed_at.insert(*driver, event.seq.0);
                        }
                        ProjectEvent::Task { task, event: TaskEvent::Reviewed(Verdict::Accept) }
                            if matches!(event.by, Actor::Agent(_)) =>
                        {
                            self.reviewed.insert(*task);
                        }
                        ProjectEvent::Task { task, event: TaskEvent::Merged { .. } } => {
                            if self.reviewed.remove(task) {
                                self.accepted(*task);
                            }
                        }
                        ProjectEvent::Round { round, event: RoundEvent::Ended(_) } => {
                            self.score(*round);
                            self.no_driver.clear();
                        }
                        ProjectEvent::SettingChanged(SettingChange::ReflectEvery(_)) => {
                            self.commit(crate::reflect::schedule_job).await;
                        }
                        // A merge that waited for the resume, or for a check that is no longer
                        // asked for, goes on.
                        ProjectEvent::Resumed => self.merges(),
                        ProjectEvent::SettingChanged(SettingChange::Check(_)) => {
                            self.merges();
                            self.no_driver.clear();
                            self.tidy = true;
                        }
                        other if could_help(other) => {
                            self.no_driver.clear();
                            self.tidy = true;
                        }
                        _ => {}
                    }
                }
                Ok(()) = self.changes.changed() => self.no_driver.clear(),
                _ = tokio::time::sleep(self.shared.room_recheck), if self.room_wait => {
                    self.room_wait = false;
                    self.no_driver.clear();
                }
                Some(msg) = msgs.recv() => match msg {
                    Msg::TurnEnded { agent, driver, after } => {
                        self.failures.remove(&agent);
                        match after {
                            crate::turns::After::Warm => self.idle(agent, driver),
                            crate::turns::After::Retired => {
                                if self.live.get(&agent).is_some_and(|l| l.driver == driver) {
                                    self.live.remove(&agent);
                                }
                            }
                            // Its last turn runs now, and it is busy until it exits.
                            crate::turns::After::HandOff(_) => {}
                        }
                    }
                    Msg::Compacted { agent, driver } => {
                        if let Some(l) = self.live.get_mut(&agent).filter(|l| l.driver == driver) {
                            l.accepted = false;
                        }
                        self.idle(agent, driver);
                    }
                    Msg::Exited { agent, driver, exit } => {
                        if self.live.get(&agent).is_some_and(|l| l.driver == driver) {
                            self.live.remove(&agent);
                        }
                        self.exited(agent, driver, exit).await;
                    }
                },
                Some(_) = self.drivers.join_next(), if !self.drivers.is_empty() => {}
                Some(_) = self.scorers.join_next(), if !self.scorers.is_empty() => {}
                Some(c) = ctl.recv() => match c {
                    Ctl::Stop { driver, ack } => self.stop(driver, ack),
                    Ctl::Resize { driver, size, ack } => self.resize(driver, size, ack),
                    Ctl::Halt { agents, ack } => self.halt(agents.as_deref(), ack),
                    Ctl::Fired { job, at, ack } => {
                        self.fired(job, at).await;
                        let _ = ack.send(());
                    }
                    Ctl::TakeBack(ack) => {
                        self.take_back().await;
                        let _ = ack.send(());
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
        }
    }

    /// Carries every merge that is underway on, each in a task of its own.
    fn merges(&self) {
        let underway = self.ctx.store.log.with_state(crate::merging::underway);
        for task in underway {
            tokio::spawn(crate::check::drive(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                task,
            ));
        }
    }

    /// Starts the eval of a round that ended, once.
    fn score(&mut self, round: RoundNo) {
        if self.scoring.insert(round) {
            self.scorers.spawn(crate::eval::score(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                round,
            ));
        }
    }

    fn idle(&mut self, agent: AgentId, driver: DriverId) {
        if let Some(l) = self.live.get_mut(&agent).filter(|l| l.driver == driver) {
            l.busy = false;
        }
    }

    /// A task was accepted: the driver that carried it is compacted, or retired, before its next
    /// turn.
    fn accepted(&mut self, task: TaskId) {
        for l in self.live.values_mut() {
            if l.carried.contains(&task) {
                l.accepted = true;
            }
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

    async fn fired(&mut self, job: Job<ProjectJob>, at: Timestamp) {
        let done = job.clone();
        let shared = Arc::clone(&self.shared);
        self.commit(move |s, clock| {
            shared
                .daemon
                .with_state(|d| jobs::fired(s, d, clock, &done, at))
        })
        .await;
        match job.does {
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver }) => {
                let agent = self
                    .live
                    .iter()
                    .find(|(_, l)| l.driver == driver && !l.busy)
                    .map(|(a, _)| *a);
                if let Some(agent) = agent {
                    self.end(agent, RetireReason::WarmTooLong).await;
                }
            }
            // A wait for a driver that ran out leaves the agent idle with its items. It tries
            // again whenever something could let it find a driver, as a waiting agent does: the
            // builder who allows a harness or mends one expects it to read what waits. An idle
            // agent that finds none records nothing, so no new wait and no new deadline begin.
            ProjectJob::Routine(ProjectRoutine::DriverWaitDeadline { agent }) => {
                let ctx = Arc::clone(&self.ctx);
                let idle = blocking(move || {
                    ctx.store
                        .log
                        .with_state(|s| s.agent(agent).map(|a| a.state == AgentState::Idle))
                })
                .await;
                if idle == Some(true) {
                    self.no_driver.insert(agent);
                }
            }
            _ => {}
        }
    }

    fn stop(&self, driver: DriverId, ack: oneshot::Sender<bool>) {
        let Some(live) = self.live.values().find(|l| l.driver == driver) else {
            let _ = ack.send(false);
            return;
        };
        let (done, stopped) = oneshot::channel();
        if live.cmds.send(Cmd::Stop(How::Builder, done)).is_err() {
            let _ = ack.send(false);
            return;
        }
        tokio::spawn(async move {
            let _ = ack.send(stopped.await.is_ok());
        });
    }

    /// Ends the drivers of `agents`, or of every agent, without waiting here: the loop goes on
    /// while they end, and the acknowledgement follows the last one.
    fn halt(&self, agents: Option<&[AgentId]>, ack: oneshot::Sender<()>) {
        let mut ending = Vec::new();
        for (agent, live) in &self.live {
            if agents.is_some_and(|a| !a.contains(agent)) {
                continue;
            }
            let (done, ended) = oneshot::channel();
            if live.cmds.send(Cmd::Stop(How::Halt, done)).is_ok() {
                ending.push(ended);
            }
        }
        tokio::spawn(async move {
            for ended in ending {
                let _ = ended.await;
            }
            let _ = ack.send(());
        });
    }

    /// Told to the driver's task, which owns its terminal. A driver that is not live answers no.
    fn resize(&self, driver: DriverId, size: Size, ack: oneshot::Sender<bool>) {
        match self.live.values().find(|l| l.driver == driver) {
            Some(live) => {
                // If the task is gone, the ack is dropped with the command, which reads as no.
                let _ = live.cmds.send(Cmd::Resize(size, ack));
            }
            None => {
                let _ = ack.send(false);
            }
        }
    }

    /// Ends `agent`'s warm driver and waits until its end is recorded and its process is gone.
    async fn end(&mut self, agent: AgentId, why: RetireReason) {
        let Some(live) = self.live.remove(&agent) else {
            return;
        };
        let (ack, done) = oneshot::channel();
        if live.cmds.send(Cmd::End(why, ack)).is_ok() {
            let _ = done.await;
        }
    }

    async fn sandbox_current(&self, agent: AgentId) -> bool {
        let ctx = Arc::clone(&self.ctx);
        let wanted = blocking(move || ctx.sandbox_mounts()).await;
        self.shared.sandboxes.current(agent, &wanted).await
    }

    /// After the builder took a grant back: every driver of the project ends, a turn under way
    /// too, and every sandbox that still shows the path goes with what runs in it. A grant can
    /// wait for an agent's next turn; taking one back cannot.
    async fn take_back(&mut self) {
        let mut stopping = Vec::new();
        let mut agents: Vec<AgentId> = self.live.keys().copied().collect();
        agents.sort();
        for agent in agents {
            match self.live.get(&agent) {
                Some(live) if live.busy => {
                    let (done, ended) = oneshot::channel();
                    if live.cmds.send(Cmd::Stop(How::TakenBack, done)).is_ok() {
                        stopping.push(ended);
                    }
                }
                Some(_) => self.end(agent, RetireReason::SandboxChanged).await,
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

    async fn shutdown(&mut self) {
        // An eval cut off here is run again when the project is next attached.
        self.scorers.abort_all();
        while self.scorers.join_next().await.is_some() {}
        let mut stopped = Vec::new();
        for live in self.live.values() {
            let (done, rx) = oneshot::channel();
            if live.cmds.send(Cmd::Stop(How::Shutdown, done)).is_ok() {
                stopped.push(rx);
            }
        }
        for rx in stopped {
            let _ = rx.await;
        }
        // Drivers that crashed or were just stopped may still be finishing, their process still
        // on record. Once every task has returned, nothing of this project's runs.
        while self.drivers.join_next().await.is_some() {}
    }

    /// After a change to the project's settings or team: every warm driver is kept or ended, as
    /// the router says, one after another. Not while a turn runs, when the orchestrator runs
    /// serially.
    async fn tidy(&mut self) {
        if self.shared.serial && self.live.values().any(|l| l.busy) {
            return;
        }
        if !std::mem::take(&mut self.tidy) {
            return;
        }
        let mut agents: Vec<AgentId> = self.live.keys().copied().collect();
        agents.sort();
        for agent in agents {
            let Some(w) = self.live.get(&agent).filter(|l| !l.busy).map(Live::warm) else {
                continue;
            };
            let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
            if let Upkeep::End(why) = blocking(move || route::upkeep(&shared, &ctx, &w)).await {
                self.end(agent, why).await;
            }
        }
    }

    /// For every agent with items waiting: give them to its warm driver, or start one, as the
    /// router decides. Agents queued for a driver go first, by rank, then the rest in the order
    /// their items came. One turn at a time when the orchestrator runs serially: the first agent
    /// that gets one.
    async fn evaluate(&mut self) {
        let serial = self.shared.serial;
        if serial && self.live.values().any(|l| l.busy) {
            return;
        }
        let skip: HashSet<AgentId> = self.no_driver.union(&self.gave_up).copied().collect();
        let ctx = Arc::clone(&self.ctx);
        let warm: HashMap<AgentId, Warm> = self.live.iter().map(|(a, l)| (*a, l.warm())).collect();
        let resuming: HashSet<AgentId> = self.handoffs.keys().copied().collect();
        let mut waiting: Vec<_> = blocking(move || {
            ctx.store.log.with_state(|s| {
                // A paused project starts no turn, and work the builder stopped waits for it.
                if s.is_paused() {
                    return Vec::new();
                }
                s.agents()
                    .filter(|a| a.state != AgentState::Retired && !skip.contains(&a.id))
                    .filter(|a| s.stop_holding(a.id).is_none())
                    .filter_map(|a| {
                        let items: Vec<_> = a.inbox.waiting().collect();
                        let queued = matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)));
                        let rank = queued.then(|| {
                            let need = Need {
                                agent: a.id,
                                purpose: Purpose::Work,
                                warm: warm.get(&a.id).cloned(),
                                avoid: Default::default(),
                                in_flight: resuming.contains(&a.id),
                            };
                            x100_router::rank(s, &need)
                        });
                        (!items.is_empty()).then_some((a.id, items, a.inbox.waiting_since(), rank))
                    })
                    .collect()
            })
        })
        .await;
        waiting
            .sort_by_key(|(_, _, since, rank)| (rank.is_none(), std::cmp::Reverse(*rank), *since));
        for (agent, items, _, _) in waiting {
            if self.live.get(&agent).is_some_and(|l| l.busy) {
                continue;
            }
            if self.turn(agent, items).await && serial {
                return;
            }
        }
    }

    /// Puts `agent`'s next turn to the router and acts on the answer. `true` if a turn or a
    /// compaction began.
    async fn turn(&mut self, agent: AgentId, items: Vec<InboxItemId>) -> bool {
        if crate::rate::before_turn(&self.shared, &self.ctx, agent).await {
            // A pause or a stop that landed while the rating was asked holds the turn, as it
            // would have before: it starts on the resume or the start again, rated already.
            let ctx = Arc::clone(&self.ctx);
            let held = blocking(move || {
                ctx.store
                    .log
                    .with_state(|s| s.is_paused() || s.stop_holding(agent).is_some())
            })
            .await;
            if held {
                return false;
            }
        }
        // A warm driver's sandbox shows what the project showed when it was made: after a grant,
        // the turn is on a new driver in a new sandbox, which shows it.
        if self.live.contains_key(&agent) && !self.sandbox_current(agent).await {
            self.end(agent, RetireReason::SandboxChanged).await;
        }
        let warm = self.live.get(&agent).map(Live::warm);
        let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
        let failed_on = self.failed_on.get(&agent).cloned();
        let in_flight = self.handoffs.contains_key(&agent);
        let (planned, task) =
            blocking(move || route::decide(&shared, &ctx, agent, warm, failed_on, in_flight)).await;
        match planned {
            // The turn is decided again once the driver has compacted.
            Ok(Planned::Reuse { compact: true }) => {
                if let Some(live) = self.live.get_mut(&agent) {
                    live.busy = true;
                    let _ = live.cmds.send(Cmd::Compact);
                }
                true
            }
            Ok(Planned::Reuse { compact: false }) => {
                self.commit(move |s, _| route::found(s, agent)).await;
                if let Some(live) = self.live.get_mut(&agent) {
                    live.busy = true;
                    live.carried.extend(task);
                    let carried = live.carried.clone();
                    let _ = live.cmds.send(Cmd::Turn { items, carried });
                }
                true
            }
            Ok(Planned::Start {
                driver,
                choice,
                ending,
            }) => {
                if let Some(e) = ending {
                    self.end(agent, e.why).await;
                }
                self.commit(move |s, _| route::found(s, agent)).await;
                self.start(agent, driver, choice, items, task);
                true
            }
            Err(why) => {
                self.no_driver.insert(agent);
                self.room_wait |= why.iter().any(|w| {
                    matches!(
                        w,
                        Incompatible::MemoryLow { .. }
                            | Incompatible::DiskLow { .. }
                            | Incompatible::BuildRoom { .. }
                    )
                });
                let deadline = (self.shared.settings)().default_wait_deadline;
                let shared = Arc::clone(&self.shared);
                self.commit(move |s, clock| {
                    shared
                        .daemon
                        .with_state(|d| route::no_driver(s, d, clock, agent, why, deadline))
                })
                .await;
                false
            }
        }
    }

    fn start(
        &mut self,
        agent: AgentId,
        driver: DriverId,
        choice: x100_router::Choice,
        items: Vec<InboxItemId>,
        task: Option<TaskId>,
    ) {
        let (cmds, rx) = mpsc::unbounded_channel();
        let carried: BTreeSet<TaskId> = task.into_iter().collect();
        self.live.insert(
            agent,
            Live {
                driver,
                cmds,
                busy: true,
                carried: carried.clone(),
                accepted: false,
            },
        );
        let start = Start {
            agent,
            driver,
            choice,
            first: items,
            carried,
            handoff: self.handoffs.remove(&agent),
        };
        self.drivers.spawn(driver::run(
            Arc::clone(&self.shared),
            Arc::clone(&self.ctx),
            start,
            rx,
            self.msgs.clone(),
        ));
    }
}
