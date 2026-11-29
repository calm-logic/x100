//! What the runner's tests share: the programs a run needs, the browser, and smaller copies of
//! the product build for tests that are not about its numbers.
#![allow(dead_code)]

// One rule for every package that starts a daemon: see the file.
#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;
pub mod numbers;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use x100_bench::arm::Arm;
use x100_bench::daemon::Programs;
use x100_bench::run::{Plan, Provider};
use x100_bench::task::Task;

pub const TASK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../bench/tasks/product-build"
);

/// The daemon's programs, built by this workspace beside this package's own. A test of this
/// package cannot name another package's binary, so they are built if missing.
pub fn programs() -> Programs {
    let bench = PathBuf::from(env!("CARGO_BIN_EXE_x100-bench"));
    let dir = bench.parent().expect("target/<profile>").to_path_buf();
    let programs = Programs::in_dir(&dir, bench);
    if !programs.x100d.exists()
        || !programs.fake_harness.exists()
        || !programs.sandbox_helper.exists()
    {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = Command::new(cargo)
            .args(["build", "-p", "x100d", "--bins"])
            .status()
            .expect("cargo runs");
        assert!(status.success(), "building x100d failed");
    }
    programs
}

/// The browser the suite plays in, or `None` where there is none and `X100_SKIP` names
/// `browser`; without one the test otherwise fails.
pub fn browser() -> Option<PathBuf> {
    match x100_bench::score::find_browser() {
        Ok(b) => Some(b),
        Err(why) => {
            available::missing("browser", &why);
            None
        }
    }
}

/// Whether this test should return at once, as `X100_SKIP` asks: a run needs a sandbox and a
/// browser, and fails without either otherwise.
pub fn skip() -> Option<PathBuf> {
    if available::skip_without_sandbox() {
        return None;
    }
    browser()
}

/// A temporary directory for a run, under the system's temporary directory rather than the
/// build's: a run's daemon listens on a socket inside it, and a socket's path is limited to about
/// a hundred bytes, which a build in an agent's worktree under `.x100/worktrees/<agent>/target`
/// already nearly uses up.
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

/// A copy of the product build in `dir` with only the scenarios named, a run's budget and a
/// round's as given, and the files of `start` added to the starting state: for a test that is
/// about the runner, not the climb, so each eval is quick.
pub fn small_task(
    dir: &Path,
    scenarios: &[&str],
    budget: &str,
    round: &str,
    start: &[(&str, &str)],
) -> PathBuf {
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
    let manifest = manifest
        .replacen(
            "budget_dollars = 3.0",
            &format!("budget_dollars = {budget}"),
            1,
        )
        .replacen(
            "round_budget_dollars = 1.0",
            &format!("round_budget_dollars = {round}"),
            1,
        );
    std::fs::write(to.join("task.toml"), manifest).unwrap();
    for (name, text) in start {
        std::fs::write(to.join("start").join(name), text).unwrap();
    }
    to
}

/// The scenarios of the climb's small task: one of each part of the reference solution, so the
/// books score 1, the loans 2, search and removal 3 and the history 4.
pub const CLIMB: [&str; 4] = ["01-", "09-", "16-", "22-"];

/// The climb's small task: the product build with [`CLIMB`]'s scenarios, a budget of $3 and
/// rounds of $1, and its team script's turns that read the score reading this suite's scores in
/// place of the product build's.
pub fn climb_task(dir: &Path) -> PathBuf {
    let to = small_task(dir, &CLIMB, "3.0", "1.0", &[]);
    let script = to.join("fake/team.toml");
    let mut text = std::fs::read_to_string(&script).unwrap();
    for (from, to) in [
        ("Raise the score from 8\"", "Raise the score from 1\""),
        ("Raise the score from 15\"", "Raise the score from 2\""),
        ("Raise the score from 21\"", "Raise the score from 3\""),
        ("Best so far: 21 ", "Best so far: 3 "),
    ] {
        assert_eq!(
            text.matches(from).count(),
            1,
            "the team script reads {from} once"
        );
        text = text.replace(from, to);
    }
    std::fs::write(&script, text).unwrap();
    to
}

/// Every file named `name` under `dir`.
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
