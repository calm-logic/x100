//! The pilot: the product build's three arms on a real provider, one run each. It spends money,
//! so it waits for the owner's yes; this says what it would run and the most it could cost, and
//! refuses a suite an agent could have seen.

use std::path::{Path, PathBuf};

use x100_core::harness::ModelName;
use x100_core::money::Money;

use crate::arm::Arm;
use crate::record::{RoundEnding, RunResult, dollars};
use crate::task::Task;

/// Where a pilot's suite belongs and how to make one, said before anything else.
pub const PRIVATE_SUITE: &str = "A pilot plays a suite held outside every git checkout. The \
    task's own suite is in the public repository, where a model may have read it in training and \
    an agent may fetch it, so a pilot that plays it measures what was read, not what was built. \
    Before the pilot: copy the task's suite directory to a directory of your own outside any \
    checkout; in every scenario keep its name and the shape of its steps, and change its data \
    (the titles, authors and names typed and looked for); check each scenario still passes \
    against the reference solution's parts; keep the copy private. Then give it to every arm's \
    run with --suite DIR.";

/// Refuses a suite inside a git checkout or under the repository this program was built from:
/// one an agent could have seen.
pub fn private_suite(suite: &Path) -> Result<(), String> {
    let real = suite
        .canonicalize()
        .map_err(|e| format!("{}: {e}", suite.display()))?;
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let checkout = real.ancestors().find(|d| d.join(".git").exists());
    let why = match checkout {
        _ if real.starts_with(&repository) => {
            format!("it is under x100's repository, {}", repository.display())
        }
        Some(dir) => format!("it is inside the git checkout at {}", dir.display()),
        None => return Ok(()),
    };
    Err(format!(
        "the pilot refuses the suite at {}: {why}.\n{PRIVATE_SUITE}",
        suite.display()
    ))
}

/// The pilot's plan in words: where its suite must be, the commands, the models and budgets, the
/// most it can spend, and, given its runs so far, whether its rounds end by their budget.
pub fn plan(task: &Task, task_dir: &str, so_far: &[RunResult]) -> String {
    let p = &task.pilot;
    let price = x100_drivers::claude::models()
        .into_iter()
        .find(|m| m.model == ModelName(p.model.clone()))
        .and_then(|m| m.levels.first().map(|(_, price)| price.rates));
    let price = match price {
        Some(r) => format!(
            "{} lists at ${} a million input tokens and ${} a million output tokens, by x100's \
             price table",
            p.model,
            dollars(r.input),
            dollars(r.output)
        ),
        None => format!("{} is not in x100's price table", p.model),
    };
    let arms = Arm::ALL.len() as u64;
    let most = Money::from_micros(p.budget.micros() * arms);
    let mut out = format!("{PRIVATE_SUITE}\n\n");
    out.push_str(&format!(
        "The pilot of {}: the arms {} on {} with {}, one run each, each with a budget of ${} \
         and rounds of ${}.\n{price}.\nThe most it can spend is ${} at list price, the three \
         budgets, plus the turns running when each budget is reached, which finish and are \
         paid for. The eval runs on this machine and costs nothing.\n\n",
        task.title,
        Arm::ALL.map(|a| a.name()).join(", "),
        p.harness,
        p.model,
        dollars(p.budget),
        dollars(p.round_budget),
        dollars(most),
    ));
    out.push_str(&rounds_so_far(so_far));
    out.push_str(
        "First, with nothing spent, the same three arms on the fake harness and this task:\n",
    );
    for arm in Arm::ALL {
        out.push_str(&format!(
            "  x100-bench run --task {task_dir} --arm {arm} --out DRY\n"
        ));
    }
    out.push_str(&format!(
        "  x100-bench report --task {task_dir} --out DRY\n\nThen, with the owner's yes:\n  \
         ANTHROPIC_API_KEY=... x100-bench run --task {task_dir} --arm solo --out PILOT --suite \
         PRIVATE --pilot\n"
    ));
    for arm in [Arm::Fixed, Arm::Evolving] {
        out.push_str(&format!(
            "  x100-bench run --task {task_dir} --arm {arm} --out PILOT --suite PRIVATE --pilot \
             --attach SOCKET\n"
        ));
    }
    out.push_str(&format!(
        "  x100-bench report --task {task_dir} --out PILOT\n  x100-bench pilot --task {task_dir} \
         --out PILOT, after each arm, to see whether its rounds ended by their budget\n\nPRIVATE \
         is the suite held outside every checkout, as above. SOCKET is a daemon started for the \
         pilot alone, on a data directory of its own, with the key connected to it in Settings, \
         the {} harness found and allowed, offering {}. Use a key of its own in a workspace of its own, so \
         the provider's usage page meters the pilot and nothing else. The solo arm's key is read \
         from ANTHROPIC_API_KEY by the runner, kept in the run's own vault, and never given to \
         the agent.\n",
        p.harness, p.model
    ));
    out
}

/// What the rounds of the runs so far cost against their round budget. A round that spends its
/// budget ends before the chief reports, so main, and the score, lag a round: a pilot whose
/// rounds end so measures its round budget, not its team.
fn rounds_so_far(runs: &[RunResult]) -> String {
    let rounds: Vec<_> = runs
        .iter()
        .flat_map(|r| r.rounds.iter().map(move |row| (r, row)))
        .filter(|(_, row)| row.ended != RoundEnding::Open)
        .collect();
    if rounds.is_empty() {
        return String::new();
    }
    let by_budget = rounds
        .iter()
        .filter(|(_, row)| row.ended == RoundEnding::Budget)
        .count();
    let mut costs: Vec<f64> = rounds
        .iter()
        .map(|(r, row)| {
            row.round_spent.micros() as f64 / r.given.round_budget.micros().max(1) as f64
        })
        .collect();
    costs.sort_by(f64::total_cmp);
    let median = costs[costs.len() / 2];
    let mut out = format!(
        "So far: {} rounds in {} runs; {by_budget} ended by their budget; the median round spent \
         {:.0}% of its round's budget.\n",
        rounds.len(),
        runs.len(),
        median * 100.0
    );
    if by_budget > 0 || median >= 0.8 {
        out.push_str(
            "WARNING: the round budget is small against what a round costs. A round that \
             spends its budget ends before the chief reports, so its work is not on main when it \
             is scored and the score lags a round: the curve then measures the round budget, not \
             the team. Give the rounds more before going on.\n",
        );
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pilot_refuses_a_suite_an_agent_could_have_seen() {
        // The task's own suite, in this repository.
        let task = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build/suite"
        ));
        let refused = private_suite(task).unwrap_err();
        assert!(refused.contains("under x100's repository"), "{refused}");
        assert!(
            refused.contains("--suite DIR"),
            "it says how to make one: {refused}"
        );

        // A copy inside some other git checkout.
        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join(".git")).unwrap();
        let inside = other.path().join("private/suite");
        std::fs::create_dir_all(&inside).unwrap();
        let refused = private_suite(&inside).unwrap_err();
        assert!(refused.contains("inside the git checkout"), "{refused}");

        // A copy held privately, in no checkout.
        let held = tempfile::tempdir().unwrap();
        assert_eq!(private_suite(held.path()), Ok(()));
    }

    #[test]
    fn the_plan_says_where_the_suite_belongs_first_and_warns_of_rounds_ended_by_their_budget() {
        use crate::arm::Given;
        use crate::record::{Ending, RoundRow};
        use crate::task::dollars;
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build"
        );
        let task = Task::read(Path::new(dir)).unwrap();
        assert!(plan(&task, dir, &[]).starts_with(PRIVATE_SUITE));

        let run = |ended: &[(RoundEnding, f64)]| RunResult {
            task: task.name.clone(),
            arm: Arm::Fixed,
            run: 1,
            on: "Claude Code, with claude-sonnet-5-5".into(),
            fake: false,
            given: Given {
                budget: dollars(50.0),
                round_budget: dollars(5.0),
                harness: "Claude Code".into(),
                model: "claude-sonnet-5-5".into(),
                project: None,
            },
            max_score: 25.0,
            ending: Ending::Budget,
            spent: dollars(10.0),
            rounds: ended
                .iter()
                .enumerate()
                .map(|(i, (e, spent))| RoundRow {
                    round: i as u32 + 1,
                    checkpoint: None,
                    ended: *e,
                    scored: *e != RoundEnding::Open,
                    spent: dollars(*spent * (i as f64 + 1.0)),
                    round_spent: dollars(*spent),
                    score: Some(5.0),
                    best: 5.0,
                    summary: Vec::new(),
                    eval_failed: None,
                    team: Vec::new(),
                })
                .collect(),
            figures: crate::curve::figures(&[], dollars(50.0), 25.0),
            team_changes: Vec::new(),
            reflections: Vec::new(),
            operator: Vec::new(),
            waiting_at_end: Vec::new(),
            chief: None,
            windows: Vec::new(),
            cache: None,
            seconds: 1.0,
        };
        let roomy = run(&[(RoundEnding::Reported, 2.0), (RoundEnding::Reported, 2.5)]);
        let said = plan(&task, dir, std::slice::from_ref(&roomy));
        assert!(
            said.contains("2 rounds in 1 runs; 0 ended by their budget"),
            "{said}"
        );
        assert!(!said.contains("WARNING"), "{said}");
        let tight = run(&[(RoundEnding::Reported, 2.0), (RoundEnding::Budget, 5.0)]);
        assert!(plan(&task, dir, &[tight]).contains("WARNING: the round budget is small"));
        let near = run(&[(RoundEnding::Reported, 4.5), (RoundEnding::Reported, 4.2)]);
        assert!(
            plan(&task, dir, &[near]).contains("WARNING"),
            "four fifths and more"
        );
    }
}
