//! The solo arm: one coding agent with the whole budget, outside x100, in a sandbox of its own,
//! told each round to improve the score.
//!
//! It runs on the same harness code and the same sandbox the daemon uses, so the agent runs as
//! an x100 driver does and the score is had as an x100 eval has it: on a clean copy of the
//! commit, in a sandbox of its own that alone is shown the suite. The loop is the runner's: a
//! round is one turn, the work is committed after it, and the next turn is told the score.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use x100_core::effort::Effort;
use x100_core::harness::ModelName;
use x100_core::money::Money;
use x100_core::objective::read_output;
use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_drivers::claude::{ClaudeCode, ClaudeCodeConfig};
use x100_drivers::fake::FakeHarness;
use x100_drivers::{
    ApiKey, CommandLine, DriverOutput, DriverSpec, Expose, Harness, Permissions, SpawnHook,
    StallPolicy,
};
use x100_sandbox::{Backend, Bubblewrap, Mount, SandboxSpec};

use x100_vault::SecretValue;

use crate::arm::Given;
use crate::egress::{self, Gate, Key};
use crate::record::{CacheRow, Ending, RoundEnding, RoundRow, RunResult};
use crate::run::{Ctx, FAKE_CLOCK};
use crate::task::Waits;
use crate::team::copy_dir;

/// The effort the solo agent works at, every turn.
pub const EFFORT: Effort = Effort::Medium;

/// The solo agent's instructions: the brief and the loop, nothing about how to build it.
fn start_pack(brief: &str) -> String {
    format!(
        "ROLE: Developer\nYou are one coding agent working alone in this repository, with no \
         team. The builder's brief follows.\n\n{brief}\n\nYou work in rounds. Each round you are \
         told the score so far; do what you judge will raise it most, and end your turn when \
         the round's work is done. Your work is committed after each turn and scored on a \
         clean copy.\n"
    )
}

fn turn_input(round: u32, best: Option<f64>, summary: &[String]) -> String {
    let mut text = format!(
        "Round {round}. Improve the score.\nBest so far: {}\n",
        best.map_or("none".to_owned(), |b| b.to_string())
    );
    if !summary.is_empty() {
        text.push_str("The last round's public summary:\n");
        for line in summary {
            text.push_str(&format!("- {line}\n"));
        }
    }
    text
}

/// Runs the solo arm. `key` is the provider's key, which goes into the run's own vault and never
/// into the agent's environment.
pub async fn run(
    ctx: &Ctx<'_>,
    key: Option<SecretValue>,
    started: Instant,
) -> Result<RunResult, String> {
    let setup = ctx.setup;
    let code = ctx.code.clone();
    copy_dir(&ctx.task.start, &code)?;
    git(&code, &["init", "-q"])?;
    commit(&code, "The starting state")?;
    let hidden = ctx.dir.join("hidden");
    copy_dir(&ctx.task.suite, &hidden)?;
    private(&hidden)?;

    let scripts = ctx.dir.join("scripts");
    std::fs::create_dir_all(&scripts).map_err(|e| format!("{e}"))?;
    let script_path = scripts.join("solo.toml");
    std::fs::write(&script_path, ctx.task.fake_script(&ctx.task.scripts.solo)?)
        .map_err(|e| format!("{e}"))?;
    let mut programs = ctx.shown.clone();
    let harness: Box<dyn Harness> = if ctx.fake {
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(Timestamp::from_millis(FAKE_CLOCK)));
        let harness = FakeHarness::new(&ctx.programs.fake_harness, &script_path, clock, None)
            .map_err(|e| format!("the solo script does not load: {e}"))?;
        // The fake harness reads its script where it runs, as the daemon's does.
        programs.extend(x100_sandbox::program_paths(&ctx.programs.fake_harness));
        programs.push(scripts.clone());
        Box::new(harness)
    } else {
        real(&mut programs)?
    };
    // The fake harness runs on no key; it is given the pilot's harness's place for one, so a fake
    // run hands its agent a key as the pilot's is handed one.
    let at = harness.api_key().unwrap_or_else(pilot_key_at);
    let gate = Gate::new(
        ctx.task.operator.ask_me_about,
        ctx.task.operator.on.get(&Waits::Held).cloned(),
    );
    let key = key.map(|value| Key {
        at: at.clone(),
        value,
    });
    let way = egress::open(&ctx.dir.join("vault"), key, &at.host, gate).await?;
    let backend = Bubblewrap::new(&ctx.programs.sandbox_helper);
    let state = ctx.dir.join("driver");
    std::fs::create_dir_all(&state).map_err(|e| format!("{e}"))?;
    let mut paths = vec![
        Mount::read_write(&state),
        Mount::read_only(&way.certificate),
    ];
    paths.extend(
        x100_sandbox::skill_asset_mounts(&ctx.dir)
            .map_err(|e| format!("the solo agent's sandbox could not be made: {e}"))?,
    );
    let sandbox = backend
        .create(SandboxSpec {
            name: format!("x100-bench-solo-{}", std::process::id()),
            dir: ctx.dir.join("sandbox"),
            worktree: code.clone(),
            programs,
            paths,
            // The proxy's route is the only way out, as for an x100 driver.
            endpoints: vec![way.endpoint],
            network: false,
        })
        .await
        .map_err(|e| format!("the solo agent's sandbox could not be made: {e}"))?;
    let mut driver = harness
        .start(DriverSpec {
            driver: egress::requester().driver,
            model: ModelName(setup.model.clone()),
            effort: EFFORT,
            dir: code.clone(),
            state,
            wrap: sandbox.wrap(),
            expose: Expose::nothing(),
            tmp: Some(sandbox.tmp()),
            start_pack: start_pack(&ctx.task.brief),
            initial_context: String::new(),
            tools: None,
            env: way.env.clone(),
            stall: StallPolicy {
                silent: Duration::from_secs(600),
                while_tool_runs: Duration::from_secs(3600),
                check_every: Duration::from_secs(1),
            },
            permissions: Permissions::AllowAll,
            on_spawn: SpawnHook::ignore(),
            login: None,
            resume: None,
            session_dir: None,
            long_cache: false,
        })
        .await
        .map_err(|e| format!("the solo agent could not start: {e}"))?;
    let control = driver.control();

    let mut spent = Money::ZERO;
    let mut usage = x100_core::money::Usage::default();
    let mut turns = 0u32;
    let mut rounds: Vec<RoundRow> = Vec::new();
    let mut best: Option<f64> = None;
    let mut summary: Vec<String> = Vec::new();
    let ending = loop {
        if spent >= setup.budget {
            break Ending::Budget;
        }
        if started.elapsed() >= ctx.wall_limit {
            break Ending::WallClock;
        }
        let n = rounds.len() as u32 + 1;
        way.gate
            .round
            .store(n, std::sync::atomic::Ordering::Relaxed);
        if let Err(e) = control.turn(turn_input(n, best, &summary)).await {
            break Ending::Failed {
                why: format!("the agent took no turn: {e}"),
            };
        }
        turns += 1;
        let mut round_spent = Money::ZERO;
        let mut interrupted = false;
        // Whether the round's own budget stopped it: a round so ended is counted, since its
        // score measures the budget more than the agent.
        let mut by_round_budget = false;
        let failed = loop {
            match driver.next().await {
                Some(DriverOutput::Spent(s)) => {
                    spent += s.cost;
                    round_spent += s.cost;
                    usage += s.usage;
                    // A round's budget, and the run's, stop the turn as they stop new turns in
                    // x100, where the solo agent's whole round is one turn.
                    if !interrupted && (round_spent >= setup.round_budget || spent >= setup.budget)
                    {
                        interrupted = true;
                        by_round_budget = round_spent >= setup.round_budget;
                        let _ = control.interrupt().await;
                    }
                }
                Some(DriverOutput::TurnEnded(_)) => break None,
                Some(DriverOutput::Failed(f)) => break Some(format!("the agent failed: {f:?}")),
                Some(_) => {}
                None => break Some("the agent's driver went away".to_owned()),
            }
        };
        if let Some(why) = failed {
            break Ending::Failed { why };
        }
        commit(&code, &format!("Round {n}"))?;
        let (score, lines, failure) = eval(ctx, &code, &hidden, n).await?;
        let (score, failure) = crate::curve::admit(score, failure, ctx.task.max_score);
        if let Some(s) = score {
            best = Some(best.map_or(s, |b: f64| b.max(s)));
        }
        rounds.push(RoundRow {
            round: n,
            ended: if by_round_budget {
                RoundEnding::Budget
            } else {
                RoundEnding::TurnEnded
            },
            scored: true,
            spent,
            round_spent,
            score,
            best: best.unwrap_or(crate::curve::FLOOR),
            summary: lines.clone(),
            eval_failed: failure,
            team: vec!["one agent".into()],
        });
        summary = lines;
        if let Some(on) = way.gate.blocked() {
            break Ending::Blocked { on };
        }
    };
    control.stop().await;
    let _ = sandbox.destroy().await;
    let scored: Vec<crate::curve::Scored> = rounds
        .iter()
        .map(|r| crate::curve::Scored {
            spent: r.spent,
            score: r.score,
        })
        .collect();
    let all_input = usage.all_input();
    let hit_rate = (all_input > 0)
        .then(|| ((u128::from(usage.cache_read) * 100) / u128::from(all_input)).min(100) as u8);
    let cache = Some(CacheRow {
        hit_rate,
        cache_read: usage.cache_read,
        all_input,
        turns,
        warm_turns: turns.saturating_sub(1),
        cold_starts: u32::from(turns > 0),
        resumed_starts: 0,
    });
    Ok(RunResult {
        task: ctx.task.name.clone(),
        arm: ctx.arm,
        run: ctx.run,
        on: ctx.on.clone(),
        fake: ctx.fake,
        given: Given {
            budget: setup.budget,
            round_budget: setup.round_budget,
            harness: setup.harness.clone(),
            model: setup.model.clone(),
            project: None,
        },
        max_score: ctx.task.max_score,
        ending,
        spent,
        figures: crate::curve::figures(&scored, setup.budget, ctx.task.max_score),
        rounds,
        team_changes: Vec::new(),
        reflections: Vec::new(),
        operator: way.gate.acts(),
        waiting_at_end: Vec::new(),
        chief: None,
        windows: Vec::new(),
        cache,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// The pilot's solo agent: Claude Code headless, as x100's own driver runs it. Its key reaches
/// the provider through the run's proxy, as an x100 driver's does. Not run: it spends money, and
/// waits for the owner's yes.
fn real(programs: &mut Vec<PathBuf>) -> Result<Box<dyn Harness>, String> {
    let program = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("claude"))
        .find(|p| p.is_file())
        .ok_or("the pilot's solo arm needs `claude` on the search path")?;
    programs.extend(x100_sandbox::program_paths(&program));
    let mut config = ClaudeCodeConfig::new();
    config.program = program;
    Ok(Box::new(ClaudeCode::new(config, Arc::new(WallClock))))
}

/// Where the pilot's harness reads its key, and the host the key goes to.
pub fn pilot_key_at() -> ApiKey {
    ClaudeCode::new(ClaudeCodeConfig::new(), Arc::new(WallClock))
        .api_key()
        .expect("Claude Code runs on a key")
}

/// The machine's clock, for a driver on a real provider.
struct WallClock;

impl Clock for WallClock {
    fn now(&self) -> Timestamp {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Timestamp::from_millis(since.as_millis() as u64)
    }
}

/// Scores the commit the code is at, as the daemon scores main: a clean copy, in a sandbox of
/// its own shown the suite, the copy and the programs, with no network.
async fn eval(
    ctx: &Ctx<'_>,
    code: &Path,
    hidden: &Path,
    round: u32,
) -> Result<(Option<f64>, Vec<String>, Option<String>), String> {
    let copy = ctx.dir.join("evals").join(round.to_string()).join("main");
    std::fs::create_dir_all(&copy).map_err(|e| format!("{e}"))?;
    let archive = std::process::Command::new("sh")
        .arg("-c")
        .arg("git -C \"$0\" archive HEAD | tar -x -C \"$1\"")
        .arg(code)
        .arg(&copy)
        .status()
        .map_err(|e| format!("main could not be copied: {e}"))?;
    if !archive.success() {
        return Err("main could not be copied".into());
    }
    let backend = Bubblewrap::new(&ctx.programs.sandbox_helper);
    let mut paths = vec![Mount::read_only(hidden)];
    paths.extend(
        x100_sandbox::skill_asset_mounts(&ctx.dir)
            .map_err(|e| format!("the eval's sandbox could not be made: {e}"))?,
    );
    let sandbox = backend
        .create(SandboxSpec {
            name: format!("x100-bench-eval-{}-{round}", std::process::id()),
            dir: ctx.dir.join("evals").join(round.to_string()).join("box"),
            worktree: copy.clone(),
            programs: ctx.shown.clone(),
            paths,
            endpoints: Vec::new(),
            network: false,
        })
        .await
        .map_err(|e| format!("the eval's sandbox could not be made: {e}"))?;
    let line = sandbox.wrap().apply(CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), command(ctx).into()],
    });
    let mut c = tokio::process::Command::new(&line.program);
    c.args(&line.args)
        .current_dir(&copy)
        .env_clear()
        .envs(
            ["PATH", "USER", "LANG", "LC_ALL"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k, v))),
        )
        .env("HOME", sandbox.home())
        .env("X100_HIDDEN", hidden)
        .env("X100_CHECKOUT", &copy)
        .env("X100_ROUND", round.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let ran = async {
        let mut child = c
            .spawn()
            .map_err(|e| format!("the eval could not start: {e}"))?;
        let mut out = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_string(&mut out).await;
        }
        let _ = child.wait().await;
        Ok::<String, String>(out)
    };
    let result = match tokio::time::timeout(ctx.task.eval_limit, ran).await {
        Ok(Ok(out)) => {
            let (score, summary) = read_output(&out);
            let failure = score
                .is_none()
                .then(|| "the eval's last line was not a number".to_owned());
            (score.map(|s| s.get()), summary, failure)
        }
        Ok(Err(why)) => (None, Vec::new(), Some(why)),
        Err(_) => (None, Vec::new(), Some("the eval ran past its limit".into())),
    };
    let _ = sandbox.destroy().await;
    let _ = std::fs::remove_dir_all(&copy);
    Ok(result)
}

fn command(ctx: &Ctx<'_>) -> String {
    crate::team::objective_command(&ctx.scorer, &ctx.browser)
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=x100-bench",
            "-c",
            "user.email=x100-bench@localhost",
        ])
        .args(args)
        .stdout(Stdio::null())
        .status()
        .map_err(|e| format!("git could not run: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {} failed in {}",
            args.join(" "),
            dir.display()
        ))
    }
}

fn commit(dir: &Path, message: &str) -> Result<(), String> {
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "-q", "--allow-empty", "-m", message])
}

/// Only the builder's user may read the suite's copy, as the daemon keeps its hidden directory.
fn private(dir: &PathBuf) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", dir.display()))
}
