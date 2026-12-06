//! One run of one arm of one task, from an empty directory to its result.
//!
//! A run's directory holds everything it made: the daemon's data, the project's code, the
//! programs its sandboxes are shown, and at the end `result.json` and `curve.csv`. While it runs
//! it holds `running.json`, naming the runner and the daemon. A directory with `running.json`
//! and no result is a run that was killed part way. It is not resumed: the next run of the same
//! arm and number stops the daemon it names, if that is still running, empties the directory
//! and starts again, since a curve pieced together from two runs would not be one run's. A run
//! that failed, such as one whose daemon was killed under it, keeps its result for the record and
//! starts again the same way.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use x100_vault::SecretValue;

use crate::arm::Arm;
use crate::daemon::{self, Daemon, Fake, Programs};
use crate::record::{RESULT, RunResult};
use crate::task::{Setup, Task};

/// What a run needs, settled before it starts.
pub struct Plan {
    pub task: Task,
    pub arm: Arm,
    /// Which run of the arm this is, from 1.
    pub run: u32,
    /// The run's own directory.
    pub dir: PathBuf,
    pub programs: Programs,
    /// The browser the suite plays in.
    pub browser: PathBuf,
    pub provider: Provider,
    pub wall_limit: Duration,
    /// The provider's key for the solo arm, which its proxy puts on the provider's requests. It
    /// is taken by the run, and never reaches the agent.
    pub key: Option<SecretValue>,
}

#[derive(Debug, Clone)]
pub enum Provider {
    /// The scripted fake harness on the fake clock: the numbers show the runner works and say
    /// nothing about the mission.
    Fake,
    /// A real provider: the pilot. An x100 arm attaches to the daemon at `socket`, which the
    /// operator started on a data directory of its own and connected a credential to.
    Real { socket: Option<PathBuf> },
}

/// What a run's parts share.
pub struct Ctx<'a> {
    pub task: &'a Task,
    pub arm: Arm,
    pub run: u32,
    pub setup: &'a Setup,
    /// The project's code directory.
    pub code: PathBuf,
    /// The programs every sandbox is shown: the runner's copy and the browser's directory.
    pub shown: Vec<PathBuf>,
    /// The runner's copy, which the eval runs.
    pub scorer: PathBuf,
    pub browser: PathBuf,
    pub wall_limit: Duration,
    /// How long nothing may happen, with nothing running and money left, before the run is idle.
    pub quiet: Duration,
    pub on: String,
    pub fake: bool,
    pub dir: &'a Path,
    pub programs: &'a Programs,
}

/// Where the fake clock starts: 2026-11-12 09:00 UTC, as the scripted dry runs do.
pub(crate) const FAKE_CLOCK: u64 = 1_794_387_600_000;
/// The seed of the daemon's choices, such as agents' looks, so two fake runs are alike.
pub const SEED: u64 = 7;

#[derive(Debug, Serialize, Deserialize)]
struct Running {
    runner: u32,
    daemon: Option<u32>,
    /// The daemon's data directory, which its command line names: a recorded process id is
    /// stopped only while it is still that daemon.
    data: PathBuf,
}

const RUNNING: &str = "running.json";

/// Runs the plan to its end and writes its result.
pub async fn run(plan: &mut Plan) -> Result<RunResult, String> {
    let key = plan.key.take();
    prepare(&plan.dir)?;
    let started = Instant::now();
    let setup = match plan.provider {
        Provider::Fake => &plan.task.fake,
        Provider::Real { .. } => &plan.task.pilot,
    };
    let programs_dir = plan.dir.join("programs");
    std::fs::create_dir_all(&programs_dir).map_err(|e| format!("{e}"))?;
    let scorer = programs_dir.join("x100-bench");
    std::fs::copy(&plan.programs.bench, &scorer)
        .map_err(|e| format!("the runner could not be copied for the eval: {e}"))?;
    let browser_dir = plan
        .browser
        .canonicalize()
        .ok()
        .and_then(|b| b.parent().map(Path::to_path_buf))
        .ok_or("the browser has no directory")?;
    let fake = matches!(plan.provider, Provider::Fake);
    let ctx = Ctx {
        task: &plan.task,
        arm: plan.arm,
        run: plan.run,
        setup,
        code: plan.dir.join("code"),
        shown: vec![programs_dir.clone(), browser_dir],
        scorer,
        browser: plan.browser.clone(),
        wall_limit: plan.wall_limit,
        quiet: if fake {
            Duration::from_secs(10)
        } else {
            Duration::from_secs(30 * 60)
        },
        on: if fake {
            "the scripted fake harness, on the fake clock".into()
        } else {
            format!("{}, with {}", setup.harness, setup.model)
        },
        fake,
        dir: &plan.dir,
        programs: &plan.programs,
    };
    let result = match plan.arm {
        Arm::Solo => crate::solo::run(&ctx, key, started).await?,
        Arm::Fixed | Arm::Evolving => team(&ctx, plan, started).await?,
    };
    result.write(&plan.dir)?;
    let _ = std::fs::remove_file(plan.dir.join(RUNNING));
    Ok(result)
}

async fn team(ctx: &Ctx<'_>, plan: &Plan, started: Instant) -> Result<RunResult, String> {
    let (daemon, socket) = match &plan.provider {
        Provider::Real {
            socket: Some(socket),
        } => (None, socket.clone()),
        Provider::Real { socket: None } => {
            return Err(
                "an x100 arm on a real provider attaches to a daemon the operator \
                        started and connected: give its socket with --attach"
                    .into(),
            );
        }
        Provider::Fake => {
            let scripts = plan.dir.join("scripts");
            std::fs::create_dir_all(&scripts).map_err(|e| format!("{e}"))?;
            let script = plan.task.fake_script(&plan.task.scripts.team)?;
            std::fs::write(scripts.join("fake.toml"), script).map_err(|e| format!("{e}"))?;
            let data = plan.dir.join("data");
            let daemon = Daemon::start(
                &plan.programs,
                &data,
                &plan.dir.join("projects"),
                Some(&Fake {
                    scripts,
                    clock: FAKE_CLOCK,
                    seed: SEED,
                }),
            )?;
            let socket = daemon.socket.clone();
            (Some(daemon), socket)
        }
    };
    note_running(
        &plan.dir,
        daemon.as_ref().and_then(Daemon::pid),
        &plan.dir.join("data"),
    )?;
    let client = daemon::connect(&socket).await?;
    let ran = crate::team::run(ctx, &client).await?;
    let result = crate::team::result(ctx, &client, ran, started.elapsed().as_secs_f64()).await;
    drop(client);
    drop(daemon);
    result
}

/// Readies the run's directory: a finished run is left alone and refused, a killed one is
/// cleared, and a new one is made.
fn prepare(dir: &Path) -> Result<(), String> {
    if found(dir) == Found::Finished {
        return Err(format!(
            "{} holds a finished run: give another run number or another directory",
            dir.display()
        ));
    }
    if let Ok(text) = std::fs::read_to_string(dir.join(RUNNING))
        && let Ok(running) = serde_json::from_str::<Running>(&text)
        && let Some(pid) = running.daemon
        && is_daemon_of(pid, &running.data)
    {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
        let until = Instant::now() + Duration::from_secs(30);
        while is_daemon_of(pid, &running.data) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)
            .map_err(|e| format!("{} could not be cleared: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    note_running(dir, None, &dir.join("data"))
}

fn note_running(dir: &Path, daemon: Option<u32>, data: &Path) -> Result<(), String> {
    let running = Running {
        runner: std::process::id(),
        daemon,
        data: data.to_path_buf(),
    };
    std::fs::write(
        dir.join(RUNNING),
        serde_json::to_string(&running).expect("serializable"),
    )
    .map_err(|e| format!("{}: {e}", dir.display()))
}

/// Whether process `pid` is alive and is a daemon on `data`: a process id the system has given
/// to something else since is left alone.
fn is_daemon_of(pid: u32, data: &Path) -> bool {
    let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
    let data = data.as_os_str().as_encoded_bytes();
    args.contains(&data)
}

/// What a run's directory holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// A run that ended by one of the endings a benchmark counts: its budget, idle, blocked or
    /// its wall-clock limit.
    Finished,
    /// A run that could not go on, such as one whose daemon was killed under it. Its result is
    /// kept for the record, and the next run of its number starts again.
    Failed,
    /// A run killed part way, which wrote no result.
    Killed,
    Nothing,
}

pub fn found(dir: &Path) -> Found {
    if dir.join(RESULT).exists() {
        match RunResult::read(dir) {
            Ok(r) if !matches!(r.ending, crate::record::Ending::Failed { .. }) => Found::Finished,
            _ => Found::Failed,
        }
    } else if dir.join(RUNNING).exists() {
        Found::Killed
    } else {
        Found::Nothing
    }
}
