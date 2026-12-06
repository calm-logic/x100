use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::check::{Checked, check};

pub const PLAN_FILE: &str = "orchestration.yml";
pub const STATE_FILE: &str = "state.json";
const ARCHIVE_DIR: &str = "archive";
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
    pub env_failures: u32,
    pub handle: Option<String>,
    pub reason: Option<String>,
    pub resources: Vec<String>,
    pub claimed_at: u64,
    pub elapsed_min: Option<u64>,
}

impl NodeState {
    pub fn pending() -> NodeState {
        NodeState {
            status: Status::Pending,
            attempt: None,
            failures: 0,
            env_failures: 0,
            handle: None,
            reason: None,
            resources: Vec::new(),
            claimed_at: 0,
            elapsed_min: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub plan_id: String,
    pub plan_digest: Option<String>,
    pub next_plan: u64,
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

    pub fn env_failures_of(&self, id: &str) -> u32 {
        self.nodes.get(id).map_or(0, |n| n.env_failures)
    }

    pub fn new_attempt(&mut self) -> String {
        self.next_attempt += 1;
        format!("a{}", self.next_attempt)
    }

    pub fn ensure_plan_id(&mut self) {
        if self.plan_id.is_empty() {
            self.advance_plan();
        }
    }

    pub fn advance_plan(&mut self) -> String {
        self.next_plan += 1;
        self.plan_id = format!("p{}", self.next_plan);
        self.plan_id.clone()
    }

    pub fn outstanding(&self) -> Vec<(&str, &str)> {
        self.nodes
            .iter()
            .filter(|(_, n)| n.status.holds_capacity())
            .map(|(id, n)| (id.as_str(), n.attempt.as_deref().unwrap_or("none")))
            .collect()
    }

    pub fn has_outstanding(&self) -> bool {
        self.nodes.values().any(|n| n.status.holds_capacity())
    }
}

pub fn has_outstanding(dir: impl AsRef<Path>) -> Result<bool, String> {
    Store::at(dir.as_ref()).has_outstanding()
}

pub struct Store {
    dir: PathBuf,
}

fn io(what: &Path) -> impl FnOnce(std::io::Error) -> String {
    let what = what.display().to_string();
    move |e| format!("{what}: {e}")
}

fn format_outstanding(open: &[(&str, &str)]) -> String {
    open.iter()
        .map(|(id, attempt)| format!("{id}: {attempt}"))
        .collect::<Vec<_>>()
        .join(", ")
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

    pub fn has_outstanding(&self) -> Result<bool, String> {
        if !self.dir.join(STATE_FILE).exists() {
            return Ok(false);
        }
        self.read(|state| Ok(state.has_outstanding()))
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

    fn write_json(path: &Path, state: &State) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
        fs::write(&tmp, text).map_err(io(&tmp))?;
        fs::rename(&tmp, path).map_err(io(path))
    }

    fn save(&self, state: &State) -> Result<(), String> {
        Self::write_json(&self.dir.join(STATE_FILE), state)
    }

    fn archive(&self, state: &State) -> Result<Option<String>, String> {
        if state.nodes.is_empty() || state.plan_id.is_empty() {
            return Ok(None);
        }
        let dir = self.dir.join(ARCHIVE_DIR);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let target = dir.join(format!("{}.state.json", state.plan_id));
        Self::write_json(&target, state)?;
        Ok(Some(state.plan_id.clone()))
    }

    pub fn sync_plan(&self, state: &mut State, digest: &str) -> Result<Option<String>, String> {
        if state.plan_digest.as_deref() == Some(digest) {
            state.ensure_plan_id();
            return Ok(None);
        }
        if state.plan_digest.is_none() || state.nodes.is_empty() {
            state.ensure_plan_id();
            state.plan_digest = Some(digest.to_owned());
            return Ok(None);
        }
        let open = state.outstanding();
        if !open.is_empty() {
            return Err(format!(
                "the plan changed while attempts are outstanding ({}): run `reconcile` and settle \
                 them before starting a new plan, or run `replan` to keep this plan's state",
                format_outstanding(&open)
            ));
        }
        let archived = self.archive(state)?;
        state.nodes.clear();
        state.advance_plan();
        state.plan_digest = Some(digest.to_owned());
        Ok(archived)
    }

    pub fn reset(&self, state: &mut State) -> Result<Option<String>, String> {
        let open = state.outstanding();
        if !open.is_empty() {
            return Err(format!(
                "cannot reset while attempts are outstanding ({}): run `reconcile` and settle them \
                 first",
                format_outstanding(&open)
            ));
        }
        let archived = self.archive(state)?;
        state.nodes.clear();
        state.advance_plan();
        state.plan_digest = None;
        Ok(archived)
    }

    pub fn replan(&self, state: &mut State, digest: &str) {
        state.ensure_plan_id();
        state.plan_digest = Some(digest.to_owned());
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
