//! One project as the orchestrator holds it: its store, and the lock every writer takes.
//!
//! A tool call, a turn's end and a job's firing each read the folded state, decide, and append.
//! Without one lock a decision could rest on a state that changed before its events were written:
//! a wait opened just after the report it waits for would wait until its deadline. So every
//! append the orchestrator makes goes through [`Writer`], which also ends the waits the new events
//! end, in the same append. The job clock appends a job's firing on its own, and the reaction to
//! it comes through here like everything else.

use std::sync::{Arc, Mutex, MutexGuard};

use x100_core::dice::Dice;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::party::Actor;
use x100_core::time::Clock;
use x100_jobs::Scheduler;
use x100_store::{Git, ProjectStore};

use crate::settle::settle;

pub(crate) type Events = Vec<(Actor, ProjectEvent)>;

pub(crate) struct ProjectCtx {
    pub id: ProjectId,
    pub store: ProjectStore,
    pub clock: Arc<dyn Clock>,
    pub dice: Arc<dyn Dice>,
    /// The daemon's settings, which the watchdog's thresholds are read from after each append.
    pub settings: crate::Settings,
    /// The project's job clock, which learns of a job only from `schedule` or a wake.
    jobs: Scheduler<ProjectState>,
    /// Held while a trial runs, so the project's trials run one after another and each one's
    /// spending is weighed against the lab's cap with nothing else spending it.
    pub lab: tokio::sync::Mutex<()>,
    /// The tasks whose check is running or queued, so a merge is checked once at a time.
    pub checking: Mutex<std::collections::HashSet<x100_core::id::TaskId>>,
    /// One lane for each branch merges go into, held while a merge into it is checked and
    /// carried on, so merges into the same branch are checked one after another, each on the
    /// branch as the one before it left it, and a check never runs on a merge that is stale
    /// before it ends.
    pub check_lanes:
        Mutex<std::collections::HashMap<crate::branches::Target, Arc<tokio::sync::Mutex<()>>>>,
    /// The project's loop, once it runs, for what a tool call asks of a running driver. Weak, so
    /// the loop still ends when its project's handle goes.
    pub ctl: std::sync::OnceLock<tokio::sync::mpsc::WeakUnboundedSender<crate::project::Ctl>>,
}

impl ProjectCtx {
    pub fn new(
        id: ProjectId,
        store: ProjectStore,
        clock: Arc<dyn Clock>,
        dice: Arc<dyn Dice>,
        settings: crate::Settings,
        jobs: Scheduler<ProjectState>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            store,
            clock,
            dice,
            settings,
            jobs,
            lab: tokio::sync::Mutex::new(()),
            checking: Mutex::new(Default::default()),
            check_lanes: Mutex::new(Default::default()),
            ctl: std::sync::OnceLock::new(),
        })
    }

    /// Stops `agent`'s running turn, if it has one, without waiting for it to stop.
    pub fn interrupt(&self, agent: x100_core::id::AgentId) {
        if let Some(ctl) = self.ctl.get().and_then(|c| c.upgrade()) {
            let (ack, _) = tokio::sync::oneshot::channel();
            let _ = ctl.send(crate::project::Ctl::Interrupt { agent, ack });
        }
    }

    /// Git for the project's code directory, once it has one. A new project has none until its
    /// CEO sets it up.
    /// What the project's sandboxes are given besides the worktree, as the builder set it.
    pub fn sandbox_setup(&self) -> x100_core::sandbox::SandboxSetup {
        self.store.log.with_state(|s| {
            s.project()
                .map(|p| p.settings.sandbox.clone())
                .unwrap_or_default()
        })
    }

    /// What every sandbox of the project shows besides its worktree: the builder's setup and
    /// grants.
    pub fn sandbox_mounts(&self) -> Vec<x100_sandbox::Mount> {
        self.store.log.with_state(crate::access::mounts)
    }

    pub fn git(&self) -> Option<Git> {
        self.store.log.with_state(git_of)
    }

    /// Takes the lock, which the project's job clock holds too while it fires a job, so no job
    /// fires between a commit's read and its append. Blocks, so it is called on a blocking
    /// thread.
    pub fn writer(&self) -> Writer<'_> {
        Writer {
            ctx: self,
            _held: self.jobs.writer(),
        }
    }

    /// Reads, decides and appends under the lock. Blocks.
    pub fn commit<R>(
        &self,
        decide: impl FnOnce(&ProjectState, &dyn Clock) -> (Events, R),
    ) -> x100_store::Result<R> {
        let w = self.writer();
        let (events, r) = w.read(|s| decide(s, &*self.clock));
        w.append(events)?;
        Ok(r)
    }
}

/// The lock, held. Reads and appends made through it see no other writer's events in between.
pub(crate) struct Writer<'a> {
    ctx: &'a ProjectCtx,
    _held: MutexGuard<'a, ()>,
}

impl Writer<'_> {
    pub fn read<T>(&self, f: impl FnOnce(&ProjectState) -> T) -> T {
        self.ctx.store.log.with_state(f)
    }

    pub fn clock(&self) -> &dyn Clock {
        &*self.ctx.clock
    }

    pub fn dice(&self) -> &dyn Dice {
        &*self.ctx.dice
    }

    /// Appends `events` as one unit, with the end of every wait they end, and wakes the job clock
    /// for any job among them. Last, it leaves the watchdog's one job due when the next piece of
    /// work could become stuck, or none ([`crate::watchdog::armed`]). Then, if they freed a slot a queued task waits for, appends that
    /// task's promotion as a unit of its own: a daemon stopped between the two promotes it when
    /// the project attaches again.
    pub fn append(&self, events: Events) -> x100_store::Result<Vec<Envelope<ProjectEvent>>> {
        let mut appended = self.append_settled(events)?;
        if !appended.is_empty() {
            let promoted = self.read(|s| crate::tools::promoted(s, &*self.ctx.clock));
            appended.extend(self.append_settled(promoted)?);
            let limits = crate::watchdog::Limits::of(&(self.ctx.settings)());
            let armed = self.read(|s| crate::watchdog::armed(s, &*self.ctx.clock, limits));
            appended.extend(self.append_settled(armed)?);
        }
        Ok(appended)
    }

    fn append_settled(
        &self,
        mut events: Events,
    ) -> x100_store::Result<Vec<Envelope<ProjectEvent>>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let ended = self.read(|s| settle(s, &events, &*self.ctx.clock));
        events.extend(ended);
        // A resume lets the jobs the pause held fire, so the clock looks again too.
        let scheduled = events
            .iter()
            .any(|(_, e)| matches!(e, ProjectEvent::JobScheduled(_) | ProjectEvent::Resumed));
        let appended = self.ctx.store.log.append_all(events)?;
        if scheduled {
            self.ctx.jobs.wake();
        }
        Ok(appended)
    }
}

/// Git for the code directory `state` records, if it records one.
pub(crate) fn git_of(state: &ProjectState) -> Option<Git> {
    state
        .project()
        .and_then(|p| p.code_dir.as_ref())
        .map(|dir| Git::new(dir.clone()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use x100_core::dice::SeededDice;
    use x100_core::id::ProjectId;
    use x100_core::testing::fernleaf;
    use x100_core::time::{Clock, FakeClock};
    use x100_jobs::Scheduler;
    use x100_store::ProjectStore;

    use super::ProjectCtx;

    /// tsk_01M8J21K21AWCJDCW1KP2QWSP6: a driver's end is appended with the cancel of its warm
    /// period's job, read as scheduled under the project's writer. The job clock fired that job
    /// without the writer, between the read and the append, and the whole append was refused
    /// ("Job in state Done does not accept Cancelled"): the end never reached the log, the driver
    /// stayed live there after its room went back, and the log held 7 drivers on a cap of 6.
    /// Firing a job now takes the writer, so it falls before a commit's read or after its append.
    #[test]
    fn the_job_clock_fires_under_the_project_writer() {
        let f = fernleaf();
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeClock::new(f.log[0].at);
        let clock: Arc<dyn Clock> = Arc::new(fake.clone());
        let store = ProjectStore::open(dir.path(), Arc::clone(&clock)).unwrap();
        let jobs = Scheduler::new(store.log.clone(), Arc::clone(&clock));
        let ctx = ProjectCtx::new(
            ProjectId::from_u128(1),
            store,
            clock,
            Arc::new(SeededDice::new(7)),
            Arc::new(x100_core::settings::DaemonSettings::default),
            jobs.clone(),
        );
        let writer = ctx.writer();
        assert!(
            jobs.try_writer().is_none(),
            "no job fires while a writer holds the log"
        );
        drop(writer);
        assert!(jobs.try_writer().is_some());
    }
}
