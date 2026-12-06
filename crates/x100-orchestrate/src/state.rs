use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::check::{Checked, check};

pub const PLAN_FILE: &str = "orchestration.yml";
pub const STATE_FILE: &str = "state.json";
const LOCK_FILE: &str = ".lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Claimed,
    Running,
    Uncertain,
    Done,
    Failed,
    Blocked,
}

impl Status {
    pub fn holds_capacity(self) -> bool {
        matches!(self, Status::Claimed | Status::Running | Status::Uncertain)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeState {
    pub status: Status,
    pub attempt: Option<String>,
    pub failures: u32,
    pub handle: Option<String>,
    pub reason: Option<String>,
    pub claimed_at: u64,
    pub elapsed_min: Option<u64>,
}

impl NodeState {
    pub fn pending() -> NodeState {
        NodeState {
            status: Status::Pending,
            attempt: None,
            failures: 0,
            handle: None,
            reason: None,
            claimed_at: 0,
            elapsed_min: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub next_attempt: u64,
    pub nodes: BTreeMap<String, NodeState>,
}

impl State {
    pub fn status_of(&self, id: &str) -> Status {
        self.nodes.get(id).map_or(Status::Pending, |n| n.status)
    }

    pub fn failures_of(&self, id: &str) -> u32 {
        self.nodes.get(id).map_or(0, |n| n.failures)
    }

    pub fn new_attempt(&mut self) -> String {
        self.next_attempt += 1;
        format!("a{}", self.next_attempt)
    }
}

pub struct Store {
    dir: PathBuf,
}

fn io(what: &Path) -> impl FnOnce(std::io::Error) -> String {
    let what = what.display().to_string();
    move |e| format!("{what}: {e}")
}

impl Store {
    pub fn at(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    pub fn plan_path(&self) -> PathBuf {
        self.dir.join(PLAN_FILE)
    }

    pub fn plan(&self) -> Result<Checked, Vec<String>> {
        let path = self.plan_path();
        let text = fs::read_to_string(&path).map_err(|e| vec![io(&path)(e)])?;
        check(&text)
    }

    fn lock(&self, exclusive: bool) -> Result<File, String> {
        fs::create_dir_all(&self.dir).map_err(io(&self.dir))?;
        let path = self.dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        let locked = if exclusive {
            file.lock()
        } else {
            file.lock_shared()
        };
        locked.map_err(io(&path))?;
        Ok(file)
    }

    fn load(&self) -> Result<State, String> {
        let path = self.dir.join(STATE_FILE);
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(io(&path)(e)),
        }
    }

    fn save(&self, state: &State) -> Result<(), String> {
        let path = self.dir.join(STATE_FILE);
        let tmp = self.dir.join(format!("{STATE_FILE}.tmp"));
        let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
        fs::write(&tmp, text).map_err(io(&tmp))?;
        fs::rename(&tmp, &path).map_err(io(&path))
    }

    pub fn read<T>(&self, f: impl FnOnce(&State) -> Result<T, String>) -> Result<T, String> {
        let _held = self.lock(false)?;
        f(&self.load()?)
    }

    pub fn change<T>(&self, f: impl FnOnce(&mut State) -> Result<T, String>) -> Result<T, String> {
        let _held = self.lock(true)?;
        let mut state = self.load()?;
        let out = f(&mut state)?;
        self.save(&state)?;
        Ok(out)
    }
}
