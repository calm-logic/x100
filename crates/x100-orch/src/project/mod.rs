use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use x100_core::agent::{AgentEvent, AgentState, Position, Waiting};
use x100_core::capacity::Priority;
use x100_core::codebase::BranchStatus;
use x100_core::driver::{
    DriverEvent, Handoff, HandoffCause, InFlight, Incompatible, NextTask, OverShare, PlannedReason,
    RetireReason, RunPurpose,
};
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessModel;
use x100_core::id::{AgentId, DriverId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, ProjectJob, ProjectRoutine};
use x100_core::objective::{RoundEvent, RoundNo, RoundState};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::{TaskEvent, Verdict};
use x100_core::time::Timestamp;
use x100_drivers::terminal::Size;
use x100_router::{Compact, Need, Upkeep, Warm};

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::driver::{self, Cmd, Exit, How, Resume, Start};
use crate::ids::new_id;
use crate::route::{self, Planned};
use crate::store::blocking;
use crate::{jobs, settle};

mod builds;
mod sweep;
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

struct Live {
    driver: DriverId,
    choice: x100_router::Choice,
    cmds: mpsc::UnboundedSender<Cmd>,
    state: LiveState,
    carried: BTreeSet<TaskId>,
    accepted: bool,
    compacted: bool,
    session: Option<String>,
    session_dir: Option<std::path::PathBuf>,
    warm_since: Option<Timestamp>,
    warm_until: Option<Timestamp>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveState {
    Busy,
    Warm,
    Ending,
}

struct Resumable {
    driver: DriverId,
    choice: x100_router::Choice,
    session: String,
    dir: Option<std::path::PathBuf>,
    task: Option<TaskId>,
    expires_at: Timestamp,
    carried: BTreeSet<TaskId>,
    accepted: bool,
}

impl Live {
    fn warm(&self) -> Warm {
        Warm {
            driver: self.driver,
            carried: self.carried.clone(),
            accepted: self.accepted,
            compacted: self.compacted,
        }
    }

    fn moving_on(&self) -> Warm {
        let mut warm = self.warm();
        warm.accepted |= !self.compacted;
        warm
    }

    fn resumable(&self, task: Option<TaskId>, now: Timestamp) -> Option<Resumable> {
        let (session, expires_at) = (self.session.clone()?, self.warm_until?);
        (now < expires_at).then(|| Resumable {
            driver: self.driver,
            choice: self.choice.clone(),
            session,
            dir: self.session_dir.clone(),
            task,
            expires_at,
            carried: self.carried.clone(),
            accepted: self.accepted,
        })
    }

    fn stop(&mut self, how: How) -> Option<oneshot::Receiver<()>> {
        let (done, stopped) = oneshot::channel();
        self.cmds.send(Cmd::Stop(how, done)).ok()?;
        self.state = LiveState::Ending;
        Some(stopped)
    }
}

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

fn by_task(
    s: &x100_core::fold::ProjectState,
    a: &x100_core::fold::AgentRecord,
    live: &[Slot],
    items: Vec<InboxItemId>,
) -> std::collections::BTreeMap<Option<TaskId>, Vec<InboxItemId>> {
    let mut grouped: std::collections::BTreeMap<Option<TaskId>, Vec<InboxItemId>> =
        Default::default();
    if crate::branches::hands_out(s, a.id) {
        grouped.insert(None, items);
        return grouped;
    }
    for id in items {
        let own = |task: &TaskId| {
            s.ancestry(*task).into_iter().find(|t| {
                a.open_tasks.contains(t)
                    || s.task_branches(*t)
                        .any(|b| b.worker == a.id && b.status == BranchStatus::Active)
            })
        };
        let task = a.items.get(&id).and_then(|item| match item {
            InboxItem::Task { task } => Some(*task),
            InboxItem::Nudge { task, .. }
            | InboxItem::Comment {
                on: x100_core::comment::Target::Task(task),
                ..
            }
            | InboxItem::Report { task }
            | InboxItem::Stopped { task }
            | InboxItem::NotMerged { task, .. }
            | InboxItem::CouldNotStart { task, .. }
            | InboxItem::TurnFailed {
                task: Some(task), ..
            } => own(task),
            _ => None,
        });
        grouped.entry(task).or_default().push(id);
    }
    if let Some(loose) = grouped.remove(&None) {
        let open = |t: &Option<TaskId>| t.is_none_or(|t| a.open_tasks.contains(&t));
        let handed = s
            .branches()
            .filter(|b| b.worker == a.id && b.status == BranchStatus::Active)
            .filter_map(|b| Some((s.task(b.task)?.seq, b.task)))
            .max()
            .map(|(_, t)| Some(t));
        let home = live
            .iter()
            .filter(|(agent, _)| *agent == a.id)
            .map(|(_, t)| (!open(t), *t))
            .min()
            .map(|(_, t)| t)
            .or_else(|| a.open_tasks.last().map(|t| Some(*t)))
            .or_else(|| grouped.keys().next().copied())
            .or(handed)
            .unwrap_or(None);
        grouped.entry(home).or_default().extend(loose);
    }
    grouped
}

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

    fn score(&mut self, round: RoundNo) {
        if self.scoring.insert(round) {
            self.scorers.spawn(crate::eval::score(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                round,
            ));
        }
    }

    fn idle(&mut self, slot: Slot, driver: DriverId, until: Option<Timestamp>) {
        if let Some(l) = self
            .live
            .get_mut(&slot)
            .filter(|l| l.driver == driver && l.state != LiveState::Ending)
        {
            l.state = LiveState::Warm;
            l.warm_since = Some(self.ctx.clock.now());
            if let Some(until) = until {
                l.warm_until = Some(until);
            }
            self.no_driver.clear();
        }
    }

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

    async fn after_merge(&mut self) {
        let ctx = Arc::clone(&self.ctx);
        let started = blocking(move || {
            ctx.commit(|s, clock| {
                let events = crate::after_merge::kick(s, clock);
                let starts = events
                    .iter()
                    .any(|(_, e)| matches!(e, ProjectEvent::AfterMergeStarted(_)));
                (events, starts)
            })
        })
        .await;
        match started {
            Ok(true) => self.carry_after_merge(true),
            Ok(false) => {}
            Err(e) => eprintln!(
                "x100: project {} could not start its after-merge run: {e}",
                self.ctx.id
            ),
        }
    }

    async fn run_after_merge(&mut self) -> Result<x100_core::git::CommitId, String> {
        let ctx = Arc::clone(&self.ctx);
        let head = blocking(move || {
            let git = ctx.git().ok_or("the project has no code folder yet")?;
            let head = git
                .resolve("HEAD")
                .map_err(|e| format!("main's commit cannot be read: {e}"))?;
            ctx.commit(|s, _| match crate::after_merge::by_hand(s, head.clone()) {
                Ok(events) => (events, Ok(head)),
                Err(why) => (Vec::new(), Err(why)),
            })
            .map_err(|e| e.to_string())?
        })
        .await?;
        self.carry_after_merge(true);
        Ok(head)
    }

    fn carry_after_merge(&mut self, fresh: bool) {
        if let Some(run) = self.ctx.store.log.with_state(crate::after_merge::Run::of) {
            self.after_merges.spawn(crate::after_merge::carry(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                run,
                fresh,
            ));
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
                let slot = self
                    .live
                    .iter()
                    .find(|(_, l)| l.driver == driver && l.state == LiveState::Warm)
                    .map(|(s, _)| *s);
                if let Some(slot) = slot {
                    let keep_chief_open = self.ctx.store.log.with_state(|s| {
                        s.project().is_some_and(|p| p.ceo == slot.0)
                            && !matches!(
                                s.agent(slot.0).map(|a| &a.state),
                                Some(AgentState::Waiting(Waiting::ForDriver(_)))
                            )
                            && x100_router::has_active_tasks(s)
                    });
                    if !keep_chief_open {
                        self.end(slot, RetireReason::WarmTooLong, None).await;
                    }
                }
            }
            ProjectJob::Routine(ProjectRoutine::AfterMerge) => self.after_merge().await,
            ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent })
                if self.held.get(&agent).is_some_and(|h| h.job == job.id) =>
            {
                self.held.remove(&agent);
            }
            _ => {}
        }
    }

    fn stop(&mut self, driver: DriverId, ack: oneshot::Sender<bool>) {
        let Some(stopped) = self
            .live
            .values_mut()
            .find(|l| l.driver == driver)
            .and_then(|l| l.stop(How::Builder))
        else {
            let _ = ack.send(false);
            return;
        };
        tokio::spawn(async move {
            let _ = ack.send(stopped.await.is_ok());
        });
    }

    fn halt(&mut self, agents: Option<&[AgentId]>, ack: oneshot::Sender<()>) {
        let mut ending = Vec::new();
        for ((agent, _), live) in &mut self.live {
            if agents.is_some_and(|a| !a.contains(agent)) {
                continue;
            }
            if let Some(ended) = live.stop(How::Halt) {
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

    fn interrupt(&self, agent: AgentId, task: Option<TaskId>, ack: oneshot::Sender<bool>) {
        let asked: Vec<_> = self
            .live
            .iter()
            .filter(|((a, slot), live)| {
                *a == agent
                    && live.state == LiveState::Busy
                    && (task.is_none() || slot.is_none() || *slot == task)
            })
            .filter_map(|(_, live)| {
                let (tx, rx) = oneshot::channel();
                live.cmds.send(Cmd::Interrupt(tx)).ok().map(|()| rx)
            })
            .collect();
        tokio::spawn(async move {
            let mut any = false;
            for stopped in asked {
                any |= stopped.await.unwrap_or(false);
            }
            let _ = ack.send(any);
        });
    }

    fn resize(&self, driver: DriverId, size: Size, ack: oneshot::Sender<bool>) {
        match self.live.values().find(|l| l.driver == driver) {
            Some(live) => {
                let _ = live.cmds.send(Cmd::Resize(size, ack));
            }
            None => {
                let _ = ack.send(false);
            }
        }
    }

    async fn end(&mut self, slot: Slot, why: RetireReason, over: Option<OverShare>) {
        let Some(live) = self.live.remove(&slot) else {
            return;
        };
        let share = (self.shared.settings)().retire_at_context;
        let past = self.ctx.store.log.with_state(|s| {
            s.driver(live.driver)
                .and_then(|d| d.context)
                .is_some_and(|fill| fill.past(share))
        });
        let keep_session = !past
            && match why {
                RetireReason::SlotNeeded | RetireReason::SandboxChanged => true,
                RetireReason::NextTask(next) => next != NextTask::Carried,
                _ => false,
            };
        match live
            .resumable(slot.1, self.ctx.clock.now())
            .filter(|_| keep_session)
        {
            Some(r) => {
                self.resumable.insert(slot, r);
            }
            None => {
                self.resumable.remove(&slot);
            }
        }
        let (ack, done) = oneshot::channel();
        if live.cmds.send(Cmd::End(why, over, ack)).is_ok() {
            let _ = done.await;
        }
        self.shared.fleet.release(live.driver);
    }

    fn lru_warm_victim(&self, exclude: &[Slot], login_blocked: bool) -> Option<Slot> {
        let (ceo, managers) = self.ctx.store.log.with_state(|s| {
            let managers: HashSet<AgentId> = s
                .project()
                .map(|p| {
                    p.team
                        .members()
                        .filter(|(_, at)| {
                            matches!(at, Position::Ceo { .. } | Position::Lead { .. })
                        })
                        .map(|(id, _)| id)
                        .collect()
                })
                .unwrap_or_default();
            (s.project().map(|p| p.ceo), managers)
        });
        let spare_managers = login_blocked && exclude.iter().all(|s| !managers.contains(&s.0));
        self.live
            .iter()
            .filter(|(s, l)| !exclude.contains(s) && l.state == LiveState::Warm)
            .filter(|(s, _)| !(spare_managers && managers.contains(&s.0)))
            .min_by_key(|(s, l)| {
                let is_ceo = ceo == Some(s.0);
                (
                    is_ceo,
                    l.warm_since.unwrap_or(Timestamp::from_millis(0)),
                    **s,
                )
            })
            .map(|(s, _)| *s)
    }

    async fn sandbox_current(&self, slot: Slot) -> bool {
        let ctx = Arc::clone(&self.ctx);
        let wanted = blocking(move || ctx.sandbox_mounts()).await;
        self.shared.sandboxes.current(slot.0, slot.1, &wanted).await
    }

    async fn take_back(&mut self) {
        let mut stopping = Vec::new();
        let mut slots: Vec<Slot> = self.live.keys().copied().collect();
        slots.sort();
        for slot in slots {
            match self.live.get_mut(&slot) {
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

    async fn shutdown(&mut self) {
        self.scorers.abort_all();
        while self.scorers.join_next().await.is_some() {}
        self.measures.abort_all();
        self.cleaners.abort_all();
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
        while self.drivers.join_next().await.is_some() {}
    }

    async fn tidy(&mut self) {
        if self.shared.serial && self.live.values().any(|l| l.state != LiveState::Warm) {
            return;
        }
        if !std::mem::take(&mut self.tidy) {
            return;
        }
        let mut slots: Vec<Slot> = self.live.keys().copied().collect();
        slots.sort();
        for slot in slots {
            let Some(w) = self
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

    async fn evaluate(&mut self) {
        if self
            .shared
            .turns_held
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let serial = self.shared.serial;
        let now = self.shared.clock.now();
        if serial && self.live.values().any(|l| l.state != LiveState::Warm) {
            return;
        }
        let skip: HashSet<AgentId> = self
            .no_driver
            .iter()
            .chain(self.held.keys())
            .chain(&self.refused)
            .chain(&self.waiting_for_removal)
            .copied()
            .collect();
        let ctx = Arc::clone(&self.ctx);
        let warm: HashMap<Slot, Warm> = self
            .live
            .iter()
            .filter(|(_, l)| l.state == LiveState::Warm)
            .map(|(s, l)| (*s, l.warm()))
            .collect();
        let resuming: HashSet<AgentId> = self.handoffs.keys().map(|(a, _)| *a).collect();
        let live: Vec<Slot> = self.live.keys().copied().collect();
        let shared = Arc::clone(&self.shared);
        let (managers, mut waiting): (_, Vec<_>) = blocking(move || {
            ctx.store.log.with_state(|s| {
                let managers = shared
                    .daemon
                    .with_state(|d| x100_router::Managers::of(s, d));
                if s.is_paused() {
                    return (managers, Vec::new());
                }
                let mut out = Vec::new();
                for a in s
                    .agents()
                    .filter(|a| a.state != AgentState::Retired && !skip.contains(&a.id))
                    .filter(|a| s.stop_holding(a.id).is_none())
                {
                    let items: Vec<_> = a.inbox.waiting().collect();
                    if items.is_empty() {
                        continue;
                    }
                    let queued = matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)));
                    let since = a.inbox.waiting_since();
                    let max_c = a.max_concurrency.max(1);
                    for (task, items) in by_task(s, a, &live, items) {
                        if !items.iter().any(|i| a.inbox.wakes(*i)) {
                            continue;
                        }
                        let slot = (a.id, task);
                        let rank = queued.then(|| {
                            let need = Need {
                                agent: a.id,
                                task,
                                purpose: RunPurpose::Work,
                                warm: warm.get(&slot).cloned(),
                                avoid: Default::default(),
                                in_flight: resuming.contains(&a.id),
                                pick: Default::default(),
                                advisory_effort: None,
                                wider_than: None,
                            };
                            x100_router::rank(s, &need)
                        });
                        let (priority, opened) = task
                            .and_then(|t| s.task(t))
                            .map_or((Priority::Normal, 0), |t| (t.priority, t.seq));
                        let order = (std::cmp::Reverse(priority), opened);
                        out.push((slot, max_c, items, (since, order), rank));
                    }
                }
                (managers, out)
            })
        })
        .await;
        self.shared.fleet.managers(self.ctx.id, managers);
        waiting.sort_by_key(|(_, _, _, since, rank)| {
            (rank.is_none(), std::cmp::Reverse(*rank), *since)
        });
        for (slot, max_c, items, _, _) in waiting {
            if self.gate.claimed(slot.0) {
                self.waiting_for_removal.insert(slot.0);
                continue;
            }
            if self
                .live
                .get(&slot)
                .is_some_and(|l| l.state != LiveState::Warm)
            {
                continue;
            }
            let mut moving_from = None;
            if !self.live.contains_key(&slot) {
                let active = self.live.keys().filter(|(a, _)| *a == slot.0).count();
                if active >= max_c as usize {
                    let idle_same = self
                        .live
                        .iter()
                        .filter(|((a, _), l)| *a == slot.0 && l.state == LiveState::Warm)
                        .min_by_key(|(s, l)| {
                            (l.warm_since.unwrap_or(Timestamp::from_millis(0)), **s)
                        })
                        .map(|(s, _)| *s);
                    match idle_same {
                        Some(from) => moving_from = Some(from),
                        None => continue,
                    }
                }
            }
            if self.turn(slot, moving_from, items, now).await && serial {
                return;
            }
        }
    }

    async fn turn(
        &mut self,
        slot: Slot,
        moving_from: Option<Slot>,
        items: Vec<InboxItemId>,
        now: Timestamp,
    ) -> bool {
        let (agent, slot_task) = slot;
        let rated = crate::rate::before_turn(&self.shared, &self.ctx, agent).await;
        if rated {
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
        if self.live.contains_key(&slot) && !self.sandbox_current(slot).await {
            self.end(slot, RetireReason::SandboxChanged, None).await;
        }
        let moving_from = match moving_from {
            Some(from) => self.moving_on(from, slot_task).await,
            None => None,
        };
        let advisory_effort = if !rated && !self.live.contains_key(&slot) {
            crate::triage::route_turn(&self.shared, &self.ctx, agent, slot_task, &items).await
        } else {
            None
        };
        let warm = match moving_from {
            Some(from) => self.live.get(&from).map(Live::moving_on),
            None => self.live.get(&slot).map(Live::warm),
        };
        let failed_on = self.failed_on.get(&agent).cloned();
        let too_long = self.too_long.get(&agent).copied();
        let in_flight = self.handoffs.contains_key(&slot);
        let (planned, task) = loop {
            let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
            let (warm_try, failed_try) = (warm.clone(), failed_on.clone());
            let (planned, task) = blocking(move || {
                route::decide(
                    &shared,
                    &ctx,
                    agent,
                    slot_task,
                    warm_try,
                    failed_try,
                    too_long,
                    in_flight,
                    advisory_effort,
                    now,
                )
            })
            .await;
            let why = planned.as_ref().err().map_or(&[][..], Vec::as_slice);
            let slot_blocked = why.iter().any(|w| {
                matches!(
                    w,
                    Incompatible::LoginFull { .. }
                        | Incompatible::LoginKeptForManagers { .. }
                        | Incompatible::MachineFull { .. }
                        | Incompatible::MemoryLow { .. }
                )
            });
            let login_blocked = why.iter().any(|w| {
                matches!(
                    w,
                    Incompatible::LoginFull { .. } | Incompatible::LoginKeptForManagers { .. }
                )
            });
            let mine = [Some(slot), moving_from];
            let mine: Vec<Slot> = mine.into_iter().flatten().collect();
            if slot_blocked && let Some(victim) = self.lru_warm_victim(&mine, login_blocked) {
                let why = if victim.0 == agent {
                    RetireReason::NextTask(NextTask::Kept)
                } else {
                    RetireReason::SlotNeeded
                };
                self.end(victim, why, None).await;
                continue;
            }
            break (planned, task);
        };
        let task = slot_task.or(task);
        match planned {
            Ok(Planned::Reuse {
                compact: Some(compact),
            }) => {
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(live) = self.live.get_mut(&moving_from.unwrap_or(slot)) {
                    live.state = LiveState::Busy;
                    live.warm_since = None;
                    let over = match compact {
                        Compact::OverShare(over) => Some(over),
                        Compact::Accepted => None,
                    };
                    let _ = live.cmds.send(Cmd::Compact(over));
                }
                true
            }
            Ok(Planned::Reuse { compact: None }) => {
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(from) = moving_from {
                    return self.carry(from, slot, items, task).await;
                }
                if let Some(live) = self.live.get_mut(&slot) {
                    live.state = LiveState::Busy;
                    live.warm_since = None;
                    live.compacted = false;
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
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(from) = moving_from {
                    let (why, over) = ending
                        .filter(|e| self.live.get(&from).is_some_and(|l| l.driver == e.driver))
                        .map_or((RetireReason::NextTask(NextTask::Kept), None), |e| {
                            (e.why, e.over)
                        });
                    let session = self
                        .live
                        .get(&from)
                        .and_then(|l| l.resumable(from.1, now))
                        .filter(|_| matches!(why, RetireReason::Unfit(_)));
                    self.end(from, why, over).await;
                    self.resumable.extend(session.map(|r| (from, r)));
                } else if let Some(e) = ending {
                    if e.over.is_some() && task.is_some() {
                        self.handoffs.insert(
                            slot,
                            Handoff {
                                replaces: e.driver,
                                cause: HandoffCause::Planned(PlannedReason::ContextFull),
                                in_flight: InFlight::Nothing,
                            },
                        );
                    }
                    self.end(slot, e.why, e.over).await;
                }
                self.start(slot, driver, choice, items, task);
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

    async fn moving_on(&mut self, from: Slot, task: Option<TaskId>) -> Option<Slot> {
        let live = self.live.get(&from)?;
        let fresh = task.is_some_and(|t| {
            self.ctx.store.log.with_state(|s| {
                s.task(t)
                    .and_then(|r| r.state.assignment())
                    .is_some_and(|a| a.fresh)
            })
        });
        let resumes = self.shared.daemon.with_state(|d| {
            d.harness(live.choice.harness)
                .is_some_and(|h| h.support.session_resume)
        });
        let why = if fresh {
            NextTask::Fresh
        } else if !resumes || live.resumable(from.1, self.ctx.clock.now()).is_none() {
            NextTask::NoSession
        } else {
            return Some(from);
        };
        self.end(from, RetireReason::NextTask(why), None).await;
        None
    }

    async fn carry(
        &mut self,
        from: Slot,
        to: Slot,
        items: Vec<InboxItemId>,
        task: Option<TaskId>,
    ) -> bool {
        let Some(live) = self.live.get(&from) else {
            return false;
        };
        let (old, choice) = (live.driver, live.choice.clone());
        let session = live.resumable(from.1, self.ctx.clock.now());
        let driver = new_id(&*self.shared.clock, DriverId::new);
        if session.is_none() || !self.shared.fleet.hand_over(old, driver) {
            self.end(from, RetireReason::NextTask(NextTask::NoSession), None)
                .await;
            return false;
        }
        self.end(from, RetireReason::NextTask(NextTask::Carried), None)
            .await;
        self.resumable.extend(session.map(|r| (to, r)));
        self.start(to, driver, choice, items, task);
        true
    }

    fn start(
        &mut self,
        slot: Slot,
        driver: DriverId,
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
        let can_resume = self.shared.daemon.with_state(|d| {
            d.harness(choice.harness)
                .is_some_and(|h| h.support.session_resume)
        });
        let resumed = if handoff.is_none() && can_resume {
            self.resumable.remove(&slot).filter(|r| {
                r.choice.harness == choice.harness
                    && r.choice.model == choice.model
                    && r.choice.machine == choice.machine
                    && now < r.expires_at
            })
        } else {
            self.resumable.remove(&slot);
            None
        };
        let (resume, mut carried, accepted) = match resumed {
            Some(r) => (
                Some(Resume {
                    from: r.driver,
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
        self.running.insert(driver, slot);
        self.live.insert(
            slot,
            Live {
                driver,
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
            driver,
            task: slot_task,
            choice,
            first: items,
            carried,
            handoff,
            resume,
            too_long,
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use x100_core::codebase::Branch;
    use x100_core::event::{Envelope, Seq};
    use x100_core::fold::ProjectState;
    use x100_core::git::CommitId;
    use x100_core::id::{BranchId, CodebaseId, InboxItemId};
    use x100_core::inbox::InboxItem;
    use x100_core::party::Actor;
    use x100_core::testing::fernleaf;

    use super::*;

    #[test]
    fn a_report_on_a_task_handed_on_whole_goes_to_that_tasks_slot() {
        let f = fernleaf();
        let mut s = ProjectState::fold(&f.log).expect("the scenario folds");
        let worker = f.frontend;
        let (first, second) = if f.landing < f.schema {
            (f.landing, f.schema)
        } else {
            (f.schema, f.landing)
        };
        for (n, task) in [first, second].into_iter().enumerate() {
            let e = Envelope {
                seq: Seq(s.seq().unwrap().0 + 1),
                at: f.log.last().unwrap().at,
                by: Actor::Daemon,
                event: ProjectEvent::BranchCreated(Branch {
                    id: BranchId::from_u128(0xb0 + n as u128),
                    codebase: CodebaseId::primary(),
                    task,
                    worker,
                    name: format!("x100/{worker}-{task}"),
                    base: CommitId("0".repeat(40)),
                    head: CommitId("0".repeat(40)),
                    status: BranchStatus::Active,
                }),
            };
            s.apply(&e).expect("folds");
        }
        let mut a = s.agent(worker).unwrap().clone();
        a.open_tasks.clear();
        let (on_first, on_second) = (InboxItemId::from_u128(1), InboxItemId::from_u128(2));
        a.items.insert(on_first, InboxItem::Report { task: first });
        a.items
            .insert(on_second, InboxItem::Report { task: second });
        let live = [(worker, Some(first)), (worker, Some(second))];
        assert_eq!(
            by_task(&s, &a, &live, vec![on_first, on_second]),
            BTreeMap::from([
                (Some(first), vec![on_first]),
                (Some(second), vec![on_second]),
            ])
        );
    }
}
