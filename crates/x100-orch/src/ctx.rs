use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use x100_core::event::{Envelope, ProjectEvent};
use x100_core::file::ContentHash;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::party::Actor;
use x100_core::thread::NewThreadItem;
use x100_core::time::Clock;
use x100_jobs::Scheduler;
use x100_store::{Git, ProjectStore};

use crate::settle::settle;

pub(crate) type Events = Vec<(Actor, ProjectEvent)>;

pub(crate) struct ProjectCtx {
    pub id: ProjectId,
    pub store: ProjectStore,
    pub data_dir: PathBuf,
    pub clock: Arc<dyn Clock>,
    pub settings: crate::Settings,
    jobs: Scheduler<ProjectState>,
    pub checking: Mutex<std::collections::HashSet<x100_core::review::MergeKey>>,
    pub check_lane: tokio::sync::Mutex<()>,
    pub ctl: std::sync::OnceLock<tokio::sync::mpsc::WeakUnboundedSender<crate::project::Ctl>>,
    #[cfg(test)]
    pub at_the_writer: std::sync::OnceLock<std::sync::mpsc::Sender<()>>,
}

impl ProjectCtx {
    pub fn new(
        id: ProjectId,
        store: ProjectStore,
        data_dir: PathBuf,
        clock: Arc<dyn Clock>,
        settings: crate::Settings,
        jobs: Scheduler<ProjectState>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            store,
            data_dir,
            clock,
            settings,
            jobs,
            checking: Mutex::new(Default::default()),
            check_lane: tokio::sync::Mutex::new(()),
            ctl: std::sync::OnceLock::new(),
            #[cfg(test)]
            at_the_writer: std::sync::OnceLock::new(),
        })
    }

    #[cfg(test)]
    pub fn holding(dir: &std::path::Path, log: Vec<Envelope<ProjectEvent>>) -> Arc<Self> {
        let clock: Arc<dyn Clock> = Arc::new(x100_core::time::FakeClock::new(log[0].at));
        let store = ProjectStore::open(dir, Arc::clone(&clock)).unwrap();
        let jobs = Scheduler::new(store.log.clone(), Arc::clone(&clock));
        let history = log.into_iter().map(|e| (e.by, e.event)).collect();
        store.log.commit_with_items(history, vec![]).unwrap();
        ProjectCtx::new(
            ProjectId::from_u128(1),
            store,
            dir.to_path_buf(),
            clock,
            Arc::new(x100_core::settings::DaemonSettings::default),
            jobs,
        )
    }

    pub fn interrupt(&self, agent: x100_core::id::AgentId, task: Option<x100_core::id::TaskId>) {
        if let Some(ctl) = self.ctl.get().and_then(|c| c.upgrade()) {
            let (ack, _) = tokio::sync::oneshot::channel();
            let _ = ctl.send(crate::project::Ctl::Interrupt { agent, task, ack });
        }
    }

    pub async fn caught_up(&self, lease: x100_core::run::Lease, settled: bool) {
        let Some(ctl) = self.ctl.get().and_then(|c| c.upgrade()) else {
            return;
        };
        let (ack, done) = tokio::sync::oneshot::channel();
        if ctl
            .send(crate::project::Ctl::CaughtUp {
                lease,
                settled,
                ack,
            })
            .is_ok()
        {
            let _ = done.await;
        }
    }

    pub fn sandbox_setup(&self) -> x100_core::sandbox::SandboxSetup {
        self.store.log.with_state(|s| {
            s.project()
                .map(|p| p.settings.sandbox.clone())
                .unwrap_or_default()
        })
    }

    pub(crate) fn code_mode(&self) -> bool {
        self.store
            .log
            .with_state(|s| s.project().is_some_and(|p| p.settings.code_mode))
    }

    pub(crate) fn sandbox_mounts(&self) -> Vec<x100_sandbox::Mount> {
        self.store.log.with_state(crate::access::mounts)
    }

    pub fn git(&self) -> Option<Git> {
        self.store.log.with_state(git_of)
    }

    pub fn writer(&self) -> Writer<'_> {
        #[cfg(test)]
        if let Some(arrived) = self.at_the_writer.get() {
            arrived.send(()).unwrap();
        }
        Writer {
            ctx: self,
            _held: self.jobs.writer(),
        }
    }

    pub fn commit<R>(
        &self,
        decide: impl FnOnce(&ProjectState, &dyn Clock) -> (Events, R),
    ) -> x100_store::Result<R> {
        let w = self.writer();
        let (events, r) = w.read(|s| decide(s, &*self.clock));
        w.append(events)?;
        Ok(r)
    }

    pub fn commit_with_items<R>(
        &self,
        decide: impl FnOnce(&ProjectState, &dyn Clock) -> (Events, Vec<NewThreadItem>, R),
    ) -> x100_store::Result<R> {
        let w = self.writer();
        let (events, items, r) = w.read(|s| decide(s, &*self.clock));
        w.append_with_items(events, items)?;
        Ok(r)
    }
}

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

    pub fn keep_bytes(&self, bytes: &[u8]) -> x100_store::Result<ContentHash> {
        self.ctx.store.files.put(bytes)
    }

    pub fn drop_bytes(&self, hash: &ContentHash) -> x100_store::Result<()> {
        if !self.read(|s| s.files().any(|f| f.file.hash == *hash)) {
            self.ctx.store.files.remove(hash)?;
        }
        Ok(())
    }

    pub fn append(&self, events: Events) -> x100_store::Result<Vec<Envelope<ProjectEvent>>> {
        self.append_with_items(events, Vec::new())
    }

    pub fn append_with_items(
        &self,
        events: Events,
        items: Vec<NewThreadItem>,
    ) -> x100_store::Result<Vec<Envelope<ProjectEvent>>> {
        let mut appended = self.append_settled_with_items(events, items)?;
        if !appended.is_empty() {
            let limits = crate::watchdog::Limits::of(&(self.ctx.settings)());
            let armed = self.read(|s| crate::watchdog::armed(s, &*self.ctx.clock, limits));
            appended.extend(self.append_settled_with_items(armed, Vec::new())?);
        }
        Ok(appended)
    }

    fn append_settled_with_items(
        &self,
        mut events: Events,
        items: Vec<NewThreadItem>,
    ) -> x100_store::Result<Vec<Envelope<ProjectEvent>>> {
        if events.is_empty() && items.is_empty() {
            return Ok(Vec::new());
        }
        if !events.is_empty() {
            let ended = self.read(|s| settle(s, &events, &*self.ctx.clock));
            events.extend(ended);
        }
        let scheduled = events
            .iter()
            .any(|(_, e)| matches!(e, ProjectEvent::JobScheduled(_) | ProjectEvent::Resumed));
        let (appended, _) = self.ctx.store.log.commit_with_items(events, items)?;
        if scheduled {
            self.ctx.jobs.wake();
        }
        Ok(appended)
    }
}

pub(crate) fn git_of(state: &ProjectState) -> Option<Git> {
    state
        .project()
        .and_then(|p| p.code_dir.as_ref())
        .map(|dir| Git::new(dir.clone()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use x100_core::id::ProjectId;
    use x100_core::testing::fernleaf;
    use x100_core::time::{Clock, FakeClock};
    use x100_jobs::Scheduler;
    use x100_store::ProjectStore;

    use super::ProjectCtx;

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
            dir.path().to_path_buf(),
            clock,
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
