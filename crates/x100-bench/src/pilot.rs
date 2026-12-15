use std::path::{Path, PathBuf};

use x100_core::harness::ModelName;
use x100_core::money::Money;

use crate::arm::Arm;
use crate::record::dollars;
use crate::task::Task;

pub(crate) const PRIVATE_SUITE: &str = "A pilot plays a suite held outside every git checkout. The \
    task's own suite is in the public repository, where a model may have read it in training and \
    an agent may fetch it, so a pilot that plays it measures what was read, not what was built. \
    Before the pilot: copy the task's suite directory to a directory of your own outside any \
    checkout; in every scenario keep its name and the shape of its steps, and change its data \
    (the titles, authors and names typed and looked for); check each scenario still passes \
    against the reference solution's parts; keep the copy private. Then give it to every arm's \
    run with --suite DIR.";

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

pub fn plan(task: &Task, task_dir: &str) -> String {
    let p = &task.pilot;
    let price = x100_harness::claude::models()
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
        "The pilot of {}: the arms {} on {} with {}, one run each, each with a budget of ${}.\n\
         {price}.\nThe most it can spend is ${} at list price, the three \
         budgets, plus the turns running when each budget is reached, which finish and are \
         paid for. The eval runs on this machine and costs nothing.\n\n",
        task.title,
        Arm::ALL.map(|a| a.name()).join(", "),
        p.harness,
        p.model,
        dollars(p.budget),
        dollars(most),
    ));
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
        "  x100-bench report --task {task_dir} --out PILOT\n\nPRIVATE \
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

#[cfg(test)]
#[path = "../tests/common/held.rs"]
mod held;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pilot_refuses_a_suite_an_agent_could_have_seen() {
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

        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join(".git")).unwrap();
        let inside = other.path().join("private/suite");
        std::fs::create_dir_all(&inside).unwrap();
        let refused = private_suite(&inside).unwrap_err();
        assert!(refused.contains("inside the git checkout"), "{refused}");

        let held = held::directory();
        assert_eq!(private_suite(held.path()), Ok(()));
    }

    #[test]
    fn the_plan_says_where_the_suite_belongs_first() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build"
        );
        let task = Task::read(Path::new(dir)).unwrap();
        assert!(plan(&task, dir).starts_with(PRIVATE_SUITE));
    }
}
