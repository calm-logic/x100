use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use x100_core::effort::Effort;
use x100_core::harness::ModelName;
use x100_core::money::Money;
use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_harness::claude::{ClaudeCode, ClaudeCodeConfig};
use x100_harness::fake::FakeHarness;
use x100_harness::{
    ApiKey, ConnectionOutput, ConnectionSpec, Expose, Harness, Permissions, SpawnHook, StallPolicy,
};
use x100_sandbox::{Backend, Bubblewrap, Mount, SandboxSpec};

use x100_vault::SecretValue;

use crate::arm::Given;
use crate::egress::{self, Gate, Key};
use crate::record::{CacheRow, Ending, RoundEnding, RoundRow, RunResult};
use crate::run::{Ctx, FAKE_CLOCK};
use crate::task::Waits;
use crate::team::copy_dir;

pub const EFFORT: Effort = Effort::Medium;

fn start_pack(brief: &str) -> String {
    format!(
        "NAME: Developer\nYou are one coding agent working alone in this repository, with no \
         team. The builder's brief follows.\n\n{brief}\n\nYou work in rounds. Each round you are \
         told the score so far; do what you judge will raise it most, and end your turn when \
         the round's work is done. Your work is committed after each turn and scored on a \
         clean copy.\n"
    )
}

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
    let hidden = crate::eval::hide_suite(ctx)?;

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
        programs.extend(x100_sandbox::program_paths(&ctx.programs.fake_harness));
        programs.push(scripts.clone());
        Box::new(harness)
    } else {
        real(&mut programs)?
    };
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
    let state = ctx.dir.join("connection");
    std::fs::create_dir_all(&state).map_err(|e| format!("{e}"))?;
    let mut paths = vec![
        Mount::read_write(&state),
        Mount::read_only(&way.certificate),
    ];
    paths.extend(
        x100_sandbox::skill_asset_mounts(ctx.dir, backend.placing())
            .map_err(|e| format!("the solo agent's sandbox could not be made: {e}"))?,
    );
    let sandbox = backend
        .create(SandboxSpec {
            name: format!("x100-bench-solo-{}", std::process::id()),
            dir: ctx.dir.join("sandbox"),
            worktree: code.clone(),
            programs,
            paths,
            endpoints: vec![way.endpoint],
            network: false,
        })
        .await
        .map_err(|e| format!("the solo agent's sandbox could not be made: {e}"))?;
    let mut lease = harness
        .start(ConnectionSpec {
            lease: egress::requester().lease,
            model: ModelName(setup.model.clone()),
            effort: EFFORT,
            dir: code.clone(),
            state,
            wrap: sandbox.wrap(),
            expose: Expose::nothing(),
            tmp: Some(sandbox.tmp()),
            system_prompt: start_pack(&ctx.task.brief),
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
            long_history: false,
            code_mode: false,
        })
        .await
        .map_err(|e| format!("the solo agent could not start: {e}"))?;
    let control = lease.control();

    let mut spent = Money::ZERO;
    let mut usage = x100_core::money::Usage::default();
    let mut turns = 0u32;
    let mut rounds: Vec<RoundRow> = Vec::new();
    let mut best: Option<f64> = None;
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
        if let Err(e) = control.turn(crate::eval::told(n, best, &rounds)).await {
            break Ending::Failed {
                why: format!("the agent took no turn: {e}"),
            };
        }
        turns += 1;
        let mut round_spent = Money::ZERO;
        let mut interrupted = false;
        let failed = loop {
            match lease.next().await {
                Some(ConnectionOutput::Spent(s)) => {
                    spent += s.cost;
                    round_spent += s.cost;
                    usage += s.usage;
                    if !interrupted && spent >= setup.budget {
                        interrupted = true;
                        let _ = control.interrupt().await;
                    }
                }
                Some(ConnectionOutput::TurnEnded(_)) => break None,
                Some(ConnectionOutput::Failed(f)) => {
                    break Some(format!("the agent failed: {f:?}"));
                }
                Some(_) => {}
                None => break Some("the agent's connection went away".to_owned()),
            }
        };
        if let Some(why) = failed {
            break Ending::Failed { why };
        }
        commit(&code, &format!("Round {n}"))?;
        let at = crate::eval::Scored {
            round: n,
            ended: if interrupted {
                RoundEnding::Budget
            } else {
                RoundEnding::TurnEnded
            },
            spent,
            round_spent,
        };
        rounds.push(crate::eval::round(ctx, &code, &hidden, at, &mut best).await?);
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
            harness: setup.harness.clone(),
            model: setup.model.clone(),
            project: None,
        },
        max_score: ctx.task.max_score,
        ending,
        spent,
        figures: crate::curve::figures(&scored, setup.budget, ctx.task.max_score),
        rounds,
        reflections: Vec::new(),
        operator: way.gate.acts(),
        waiting_at_end: Vec::new(),
        windows: Vec::new(),
        cache,
        seconds: started.elapsed().as_secs_f64(),
    })
}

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

pub fn pilot_key_at() -> ApiKey {
    ClaudeCode::new(ClaudeCodeConfig::new(), Arc::new(WallClock))
        .api_key()
        .expect("Claude Code runs on a key")
}

struct WallClock;

impl Clock for WallClock {
    fn now(&self) -> Timestamp {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Timestamp::from_millis(since.as_millis() as u64)
    }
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
