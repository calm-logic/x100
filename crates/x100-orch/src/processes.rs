use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use x100_core::run::Lease;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    pid: u32,
    started: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaped {
    pub lease: String,
    pub pid: u32,
}

#[cfg(feature = "testing")]
pub type BeforeForget = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

pub struct ProcessRegistry {
    path: PathBuf,
    live: Mutex<BTreeMap<String, Vec<Entry>>>,
    #[cfg(feature = "testing")]
    before_forget: Mutex<Option<BeforeForget>>,
}

impl ProcessRegistry {
    pub fn open_and_reap(path: impl Into<PathBuf>) -> std::io::Result<(Self, Vec<Reaped>)> {
        let path = path.into();
        let old: BTreeMap<String, Vec<Entry>> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut reaped = Vec::new();
        let old = old
            .into_iter()
            .flat_map(|(lease, entries)| entries.into_iter().map(move |e| (lease.clone(), e)));
        for (lease, entry) in old {
            let ours = match start_time(entry.pid) {
                None => true,
                Some(started) => started == entry.started,
            };
            if ours && kill_group(entry.pid) {
                reaped.push(Reaped {
                    lease,
                    pid: entry.pid,
                });
            }
        }
        let registry = Self {
            path,
            live: Mutex::new(BTreeMap::new()),
            #[cfg(feature = "testing")]
            before_forget: Mutex::new(None),
        };
        registry.write(&BTreeMap::new())?;
        Ok((registry, reaped))
    }

    pub fn record(&self, lease: Lease, pid: u32) -> std::io::Result<()> {
        self.record_named(&lease.to_string(), pid)
    }

    pub fn forget(&self, lease: Lease) -> std::io::Result<()> {
        self.forget_named(&lease.to_string())
    }

    pub(crate) fn record_named(&self, owner: &str, pid: u32) -> std::io::Result<()> {
        let entry = Entry {
            pid,
            started: start_time(pid).unwrap_or_default(),
        };
        let mut live = self.live.lock().expect("registry lock");
        live.entry(owner.to_owned()).or_default().push(entry);
        self.write(&live)
    }

    #[cfg(feature = "testing")]
    pub fn before_forget(&self, hook: BeforeForget) {
        *self.before_forget.lock().expect("hook lock") = Some(hook);
    }

    pub(crate) fn forget_named(&self, owner: &str) -> std::io::Result<()> {
        #[cfg(feature = "testing")]
        if let Some(hook) = self.before_forget.lock().expect("hook lock").clone() {
            hook(owner);
        }
        let mut live = self.live.lock().expect("registry lock");
        live.remove(owner);
        self.write(&live)
    }

    fn write(&self, live: &BTreeMap<String, Vec<Entry>>) -> std::io::Result<()> {
        let part = self.path.with_extension("part");
        std::fs::write(&part, serde_json::to_vec(live).expect("a list serialises"))?;
        std::fs::rename(&part, &self.path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn start_time(pid: u32) -> Option<String> {
    let mut ps = Command::new("ps");
    ps.args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let started = {
        let _starting = x100_core::starting::brief();
        ps.spawn()
    };
    let out = started.ok()?.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn kill_group(pgid: u32) -> bool {
    let Ok(id) = i32::try_from(pgid) else {
        return false;
    };
    if x100_harness::group_is_empty(pgid) {
        return false;
    }
    let _ = killpg(Pid::from_raw(id), Signal::SIGKILL);
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until && !x100_harness::group_is_empty(pgid) {
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}
