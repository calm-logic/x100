use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use x100_core::money::Money;
use x100_harness::CommandLine;
use x100_sandbox::{Backend, Bubblewrap, Mount, SandboxSpec};

use crate::record::{RoundEnding, RoundRow};
use crate::run::Ctx;

pub(crate) fn hide_suite(ctx: &Ctx<'_>) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let hidden = ctx.dir.join("hidden");
    crate::team::copy_dir(&ctx.task.suite, &hidden)?;
    std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", hidden.display()))?;
    Ok(hidden)
}

pub(crate) struct Scored {
    pub round: u32,
    pub ended: RoundEnding,
    pub spent: Money,
    pub round_spent: Money,
}

pub(crate) async fn round(
    ctx: &Ctx<'_>,
    code: &Path,
    hidden: &Path,
    at: Scored,
    best: &mut Option<f64>,
) -> Result<RoundRow, String> {
    let (score, summary, failure) = eval(ctx, code, hidden, at.round).await?;
    let (score, eval_failed) = crate::curve::admit(score, failure, ctx.task.max_score);
    if let Some(s) = score {
        *best = Some(best.map_or(s, |b| b.max(s)));
    }
    Ok(RoundRow {
        round: at.round,
        ended: at.ended,
        spent: at.spent,
        round_spent: at.round_spent,
        score,
        best: best.unwrap_or(crate::curve::FLOOR),
        summary,
        eval_failed,
    })
}

fn standing(best: Option<f64>, rounds: &[RoundRow]) -> (String, u32) {
    let flat = crate::curve::rounds_without_a_rise(rounds.iter().map(|r| r.best));
    (best.map_or("none".to_owned(), |b| b.to_string()), flat)
}

pub(crate) fn round_title(round: u32, best: Option<f64>, rounds: &[RoundRow]) -> String {
    let (best, flat) = standing(best, rounds);
    format!("Round {round}: raise {best}, flat for {flat}")
}

pub(crate) fn told(round: u32, best: Option<f64>, rounds: &[RoundRow]) -> String {
    let summary = rounds.last().map_or(&[][..], |r| &r.summary[..]);
    let (best, flat) = standing(best, rounds);
    let mut text = format!(
        "Round {round}. Improve the score.\nBest so far: {best}\nRounds without a rise: {flat}\n"
    );
    if !summary.is_empty() {
        text.push_str("The last round's public summary:\n");
        for line in summary {
            text.push_str(&format!("- {line}\n"));
        }
    }
    text
}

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
        x100_sandbox::skill_asset_mounts(ctx.dir, backend.placing())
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
            (score, summary, failure)
        }
        Ok(Err(why)) => (None, Vec::new(), Some(why)),
        Err(_) => (None, Vec::new(), Some("the eval ran past its limit".into())),
    };
    let _ = sandbox.destroy().await;
    let _ = std::fs::remove_dir_all(&copy);
    Ok(result)
}

fn command(ctx: &Ctx<'_>) -> String {
    format!(
        "{} score --suite \"$X100_HIDDEN\" --app \"$X100_CHECKOUT\" --browser {}",
        quote(&ctx.scorer),
        quote(&ctx.browser)
    )
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}

pub(crate) const SUMMARY_LINES: usize = 20;

const SUMMARY_CHARS: usize = 200;

pub fn read_output(stdout: &str) -> (Option<f64>, Vec<String>) {
    let score = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .and_then(|l| l.parse::<f64>().ok())
        .filter(|s| s.is_finite());
    let summary = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("summary: "))
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control() && !x100_core::review::is_format(*c))
                .take(SUMMARY_CHARS)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|l| !l.is_empty())
        .take(SUMMARY_LINES)
        .collect();
    (score, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_score_is_the_last_line_and_only_marked_lines_are_its_summary() {
        let out =
            "summary: 2 of 3 passed\nsecret expected output: 42\nsummary: failed: login\n\n 2 \n";
        let (score, summary) = read_output(out);
        assert_eq!(score, Some(2.0));
        assert_eq!(summary, ["2 of 3 passed", "failed: login"]);
        assert_eq!(read_output("12\npassed\n").0, None);
        assert_eq!(read_output("NaN\n").0, None);
    }

    #[test]
    fn a_summary_line_is_cut_at_200_characters_and_loses_control_and_format_characters() {
        let long = "x".repeat(1000);
        let mut out = String::new();
        for i in 0..50 {
            out.push_str(&format!("summary: {i}\u{1b}[31m{long}\n"));
        }
        out.push_str("3\n");
        let (score, summary) = read_output(&out);
        assert_eq!(score, Some(3.0));
        assert_eq!(summary.len(), SUMMARY_LINES);
        assert!(summary.iter().all(|l| l.chars().count() == SUMMARY_CHARS));
        assert!(summary.iter().all(|l| !l.contains('\u{1b}')));
        assert!(summary[0].starts_with("0[31mxx"));
        let (_, last) =
            read_output("summary: pass\u{202e}deliaf\u{202c} x\u{200b}y\u{feff}\u{e0041}\n1\n");
        assert_eq!(last, ["passdeliaf xy"]);
    }
}
