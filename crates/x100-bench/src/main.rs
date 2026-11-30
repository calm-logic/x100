//! The benchmark's runner.
//!
//! - `x100-bench run --task DIR --arm solo|fixed|evolving --out DIR [--run N] [--suite DIR]
//!   [--pilot [--attach SOCKET]] [--wall-limit SECS]`: runs one arm of one task once, to its
//!   budget, into `DIR/<arm>-<N>`. `--suite` plays a suite of the same scenarios held elsewhere;
//!   with `--pilot` it must be held outside every git checkout.
//! - `x100-bench report --task DIR --out DIR`: writes `DIR/report.html` from the runs in `DIR`.
//! - `x100-bench pilot --task DIR [--out DIR]`: what the pilot would run and the most it could
//!   cost, and with the pilot's runs so far, whether its rounds end by their budget. It starts
//!   nothing.
//! - `x100-bench score --suite DIR --app DIR --browser PATH`: plays a hidden suite against an
//!   app and prints the score last, as an objective's command must. The eval runs this.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use x100_bench::arm::Arm;
use x100_bench::daemon::Programs;
use x100_bench::run::{Plan, Provider};
use x100_bench::task::Task;

const USAGE: &str = "usage:
  x100-bench run --task DIR --arm solo|fixed|evolving --out DIR [--run N] [--suite DIR] [--pilot [--attach SOCKET]] [--wall-limit SECS]
  x100-bench report --task DIR --out DIR
  x100-bench pilot --task DIR [--out DIR]
  x100-bench score --suite DIR --app DIR --browser PATH";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let done = match args.first().map(String::as_str) {
        Some("run") => runtime.block_on(run(&args[1..])),
        Some("report") => report(&args[1..]),
        Some("pilot") => pilot(&args[1..]),
        Some("score") => return runtime.block_on(score(&args[1..])),
        _ => Err(USAGE.to_owned()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100-bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn needed(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name).ok_or_else(|| format!("{name} is needed\n{USAGE}"))
}

async fn run(args: &[String]) -> Result<(), String> {
    let mut task = Task::read(&PathBuf::from(needed(args, "--task")?))?;
    if let Some(suite) = flag(args, "--suite") {
        task.use_suite(&PathBuf::from(suite))?;
    }
    let arm: Arm = needed(args, "--arm")?.parse()?;
    let out = std::path::absolute(needed(args, "--out")?).map_err(|e| format!("--out: {e}"))?;
    let run: u32 = flag(args, "--run")
        .map(|n| n.parse().map_err(|_| "--run takes a number".to_owned()))
        .transpose()?
        .unwrap_or(1);
    let pilot = args.iter().any(|a| a == "--pilot");
    if pilot {
        x100_bench::pilot::private_suite(&task.suite)?;
    }
    // The solo agent's key is read here and handed to the run's vault, never to the agent.
    let key = if pilot && arm == Arm::Solo {
        let at = x100_bench::solo::pilot_key_at();
        let value = std::env::var(&at.env).map_err(|_| {
            format!(
                "the pilot's solo arm runs {} on an API key: set {}",
                task.pilot.harness, at.env
            )
        })?;
        Some(x100_vault::SecretValue::from(value))
    } else {
        None
    };
    let provider = if pilot {
        Provider::Real {
            socket: flag(args, "--attach").map(PathBuf::from),
        }
    } else {
        Provider::Fake
    };
    let wall_limit = Duration::from_secs(
        flag(args, "--wall-limit")
            .map(|n| {
                n.parse()
                    .map_err(|_| "--wall-limit takes seconds".to_owned())
            })
            .transpose()?
            .unwrap_or(if pilot { 12 * 3600 } else { 1800 }),
    );
    let mut plan = Plan {
        dir: out.join(format!("{arm}-{run}")),
        task,
        arm,
        run,
        programs: Programs::beside_me()?,
        browser: x100_bench::score::find_browser()?,
        provider,
        wall_limit,
        key,
    };
    let result = x100_bench::run::run(&mut plan).await?;
    println!(
        "{} {arm} run {run}: {}; spent {} of {}; final score {} of {}; {:.1}% of the most area",
        result.task,
        result.ending.words(),
        x100_bench::record::dollars(result.spent),
        x100_bench::record::dollars(result.given.budget),
        result.figures.final_score,
        result.max_score,
        result.figures.share * 100.0
    );
    Ok(())
}

fn report(args: &[String]) -> Result<(), String> {
    let task = Task::read(&PathBuf::from(needed(args, "--task")?))?;
    let out = PathBuf::from(needed(args, "--out")?);
    let path = x100_bench::report::write(&task, &out)?;
    println!("{}", path.display());
    Ok(())
}

fn pilot(args: &[String]) -> Result<(), String> {
    let dir = needed(args, "--task")?;
    let task = Task::read(&PathBuf::from(&dir))?;
    let so_far = match flag(args, "--out") {
        Some(out) => x100_bench::report::results(&PathBuf::from(out))?,
        None => Vec::new(),
    };
    print!("{}", x100_bench::pilot::plan(&task, &dir, &so_far));
    Ok(())
}

async fn score(args: &[String]) -> ExitCode {
    let (Some(suite), Some(app), Some(browser)) = (
        flag(args, "--suite"),
        flag(args, "--app"),
        flag(args, "--browser"),
    ) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let suite = match x100_bench::suite::Suite::read(&PathBuf::from(suite)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("x100-bench: {e}");
            return ExitCode::FAILURE;
        }
    };
    match x100_bench::score::play(&suite, &PathBuf::from(app), &PathBuf::from(browser)).await {
        Ok(outcomes) => {
            for o in &outcomes {
                if let Some(why) = &o.failed {
                    eprintln!("failed: {}: {why}", o.name);
                }
            }
            print!("{}", x100_bench::score::printed(&outcomes));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("x100-bench: {e}");
            ExitCode::FAILURE
        }
    }
}
