use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::event::{Envelope, ProjectEvent};
use x100_core::party::Actor;
use x100_core::thread::{NewThreadItem, ThreadItem};
use x100_core::time::Clock;

use crate::error::{Result, io};
use crate::files::FileStore;
use crate::log::{DaemonLog, ProjectLog};
use crate::terminal::Terminals;
use crate::threads::{ThreadStore, UpsertOutcome};

pub const DATABASE: &str = "store.sqlite";

#[derive(Clone)]
pub struct ProjectStore {
    pub log: ProjectLog,
    pub threads: ThreadStore,
    pub terminals: Terminals,
    pub files: FileStore,
    pub dir: PathBuf,
}

impl ProjectStore {
    pub fn open(dir: &Path, clock: Arc<dyn Clock>) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let db = dir.join(DATABASE);
        let log = ProjectLog::open_with_threads(&db, clock)?;
        let threads = ThreadStore::from_log(log.clone());
        Ok(Self {
            log,
            threads,
            terminals: Terminals::open(&db)?,
            files: FileStore::open(dir.join("files"))?,
            dir: dir.to_owned(),
        })
    }

    pub fn scratch(&self) -> PathBuf {
        self.dir.join("scratch")
    }

    pub fn set_redactor(&self, clean: impl Fn(&str) -> String + Send + Sync + 'static) {
        self.log.set_redactor(Arc::new(clean));
    }

    pub fn index_threads(
        &self,
        clean: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> Result<()> {
        self.set_redactor(clean);
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    pub fn commit_with_items(
        &self,
        events: Vec<(Actor, ProjectEvent)>,
        items: Vec<NewThreadItem>,
    ) -> Result<(
        Vec<Envelope<ProjectEvent>>,
        Vec<(UpsertOutcome, ThreadItem)>,
    )> {
        self.log.commit_with_items(events, items)
    }

    pub fn inject_fault_between_item_and_event(&self) {
        self.log.inject_fault_between_item_and_event();
    }

    pub fn total_changes(&self) -> u64 {
        self.log.total_changes()
    }
}

pub fn project_dir(data_dir: &Path, id: impl std::fmt::Display) -> PathBuf {
    data_dir.join("projects").join(id.to_string())
}

pub fn open_daemon_log(dir: &Path, clock: Arc<dyn Clock>) -> Result<DaemonLog> {
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    DaemonLog::open(&dir.join("daemon.sqlite"), clock)
}

pub fn database_path(store_dir: &Path) -> PathBuf {
    store_dir.join(DATABASE)
}
