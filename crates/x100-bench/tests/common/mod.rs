#![allow(dead_code)]

#[path = "../../../x100d/tests/common/any_host.rs"]
pub mod any_host;
#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;
pub mod numbers;

use std::path::{Path, PathBuf};
use std::time::Duration;

use x100_bench::arm::Arm;
use x100_bench::daemon::Programs;
use x100_bench::run::{Plan, Provider};
use x100_bench::task::Task;

pub const TASK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../bench/tasks/product-build"
);

#[path = "../../../x100d/tests/common/binary.rs"]
mod binary_helper;

pub fn programs() -> Programs {
    let bench = PathBuf::from(env!("CARGO_BIN_EXE_x100-bench"));
    let dir = bench.parent().expect("target/<profile>").to_path_buf();
    let programs = Programs::in_dir(&dir, bench);
    assert!(
        programs.fake_harness.exists() && programs.sandbox_helper.exists(),
        "x100d programs not found in {}: run `cargo build -p x100d`",
        dir.display()
    );
    binary_helper::binary_in_dir(&dir, "x100d");
    programs
}

pub fn browser() -> Option<PathBuf> {
    match x100_bench::score::find_browser() {
        Ok(b) => Some(b),
        Err(why) => {
            available::missing("browser", &why);
            None
        }
    }
}

pub fn skip() -> Option<PathBuf> {
    if available::skip_without_sandbox() {
        return None;
    }
    browser()
}

pub fn dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary directory")
}

pub fn plan(task: &Task, arm: Arm, run: u32, out: &Path, browser: &Path) -> Plan {
    Plan {
        task: task.clone(),
        arm,
        run,
        dir: out.join(format!("{arm}-{run}")),
        programs: programs(),
        browser: browser.to_path_buf(),
        provider: Provider::Fake,
        wall_limit: Duration::from_secs(900),
        key: None,
    }
}

pub fn small_task(dir: &Path, scenarios: &[&str], budget: &str, start: &[(&str, &str)]) -> PathBuf {
    let to = dir.join("task");
    x100_bench::team::copy_dir(Path::new(TASK), &to).expect("the task is copied");
    for entry in std::fs::read_dir(to.join("suite/scenarios"))
        .unwrap()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !scenarios.iter().any(|s| name.starts_with(s)) {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }
    let manifest = std::fs::read_to_string(to.join("task.toml")).unwrap();
    let manifest = manifest.replacen(
        "budget_dollars = 3.0",
        &format!("budget_dollars = {budget}"),
        1,
    );
    std::fs::write(to.join("task.toml"), manifest).unwrap();
    for (name, text) in start {
        std::fs::write(to.join("start").join(name), text).unwrap();
    }
    to
}

pub const CLIMB: [&str; 4] = ["01-", "09-", "16-", "22-"];

pub fn climb_task(dir: &Path) -> PathBuf {
    let to = small_task(dir, &CLIMB, "3.0", &[]);
    let script = to.join("fake/team.toml");
    let text = std::fs::read_to_string(&script).unwrap();
    let from = "Raise the score from 8\"";
    assert_eq!(
        text.matches(from).count(),
        1,
        "the team script reads {from} once"
    );
    std::fs::write(&script, text.replace(from, "Raise the score from 1\"")).unwrap();
    to
}

pub fn find(dir: &Path, name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_symlink() {
            continue;
        }
        if p.is_dir() {
            out.extend(find(&p, name));
        } else if p.file_name().is_some_and(|n| n == name) {
            out.push(p);
        }
    }
    out
}

pub fn corrections(run_dir: &Path) -> usize {
    let projects: Vec<PathBuf> = std::fs::read_dir(run_dir.join("data/projects"))
        .expect("the run kept its daemon's projects")
        .map(|e| e.expect("a project entry").path())
        .filter(|p| p.join(x100_store::DATABASE).exists())
        .collect();
    assert_eq!(projects.len(), 1, "one project in {}", run_dir.display());
    let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(
        x100_core::time::Timestamp::EPOCH,
    ));
    let store = x100_store::ProjectStore::open(&projects[0], clock).expect("the project opens");
    store.log.with_state(|s| {
        s.signals()
            .iter()
            .filter(|g| g.kind == x100_core::signal::SignalKind::Corrected)
            .count()
    })
}
