use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use x100_core::action::AskMeAbout;
use x100_core::money::Money;

use crate::suite::{Suite, read_toml};

#[derive(Debug, Clone)]
pub struct Task {
    pub dir: PathBuf,
    pub name: String,
    pub title: String,
    pub brief: String,
    pub start: PathBuf,
    pub suite: PathBuf,
    pub max_score: f64,
    pub operator: Operator,
    pub eval_limit: Duration,
    pub fake: Setup,
    pub pilot: Setup,
    pub scripts: FakeScripts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    pub budget: Money,
    pub round_budget: Money,
    pub harness: String,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct FakeScripts {
    pub team: PathBuf,
    pub solo: PathBuf,
    pub parts: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskFile {
    name: String,
    title: String,
    brief: PathBuf,
    start: PathBuf,
    suite: PathBuf,
    operator: PathBuf,
    eval_limit_secs: u64,
    fake: SetupFile,
    pilot: SetupFile,
    scripts: ScriptsFile,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupFile {
    budget_dollars: f64,
    round_budget_dollars: f64,
    harness: String,
    model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptsFile {
    team: PathBuf,
    solo: PathBuf,
    parts: PathBuf,
}

pub fn dollars(d: f64) -> Money {
    Money::from_micros((d * 1_000_000.0).round() as u64)
}

impl SetupFile {
    fn setup(self) -> Result<Setup, String> {
        let s = Setup {
            budget: dollars(self.budget_dollars),
            round_budget: dollars(self.round_budget_dollars),
            harness: self.harness,
            model: self.model,
        };
        if s.round_budget > s.budget || s.round_budget == Money::ZERO {
            return Err("a round's budget must be above nothing and within the run's".into());
        }
        Ok(s)
    }
}

impl Task {
    pub fn read(dir: &Path) -> Result<Task, String> {
        let file: TaskFile = read_toml(&dir.join("task.toml"))?;
        let brief_path = dir.join(&file.brief);
        let brief = std::fs::read_to_string(&brief_path)
            .map_err(|e| format!("{} cannot be read: {e}", brief_path.display()))?;
        let suite = dir.join(&file.suite);
        let max_score = Suite::read(&suite)?.scenarios.len() as f64;
        let operator = Operator::read(&dir.join(&file.operator))?;
        Ok(Task {
            dir: dir.to_path_buf(),
            name: file.name,
            title: file.title,
            brief,
            start: dir.join(&file.start),
            suite,
            max_score,
            operator,
            eval_limit: Duration::from_secs(file.eval_limit_secs),
            fake: file.fake.setup()?,
            pilot: file.pilot.setup()?,
            scripts: FakeScripts {
                team: dir.join(&file.scripts.team),
                solo: dir.join(&file.scripts.solo),
                parts: dir.join(&file.scripts.parts),
            },
        })
    }

    pub fn use_suite(&mut self, dir: &Path) -> Result<(), String> {
        let names = |s: Suite| s.scenarios.into_iter().map(|c| c.name).collect::<Vec<_>>();
        let own = names(Suite::read(&self.suite)?);
        let other = Suite::read(dir)?;
        let theirs = names(other.clone());
        if theirs != own {
            return Err(format!(
                "{} is not a suite of {}: its scenarios are not the task's own by name, in order",
                dir.display(),
                self.name
            ));
        }
        self.suite = dir.to_path_buf();
        self.max_score = other.scenarios.len() as f64;
        Ok(())
    }

    pub(crate) fn fake_script(&self, path: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        let mut out = String::new();
        for line in text.lines() {
            match line
                .trim()
                .strip_prefix("@@part:")
                .and_then(|r| r.strip_suffix("@@"))
            {
                Some(part) => out.push_str(&writes(&self.scripts.parts.join(part))?),
                None => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        Ok(out)
    }
}

fn writes(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut out = String::new();
    for (rel, text) in files {
        if text.contains("'''") || text.contains("{{") {
            return Err(format!(
                "{rel} holds ''' or {{{{, which a fake harness script cannot carry"
            ));
        }
        out.push_str(&format!(
            "  {{ write = \"{rel}\", content = '''\n{text}''' }},\n"
        ));
    }
    if out.is_empty() {
        return Err(format!("{} holds no file", dir.display()));
    }
    Ok(out)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else {
            let rel = path
                .strip_prefix(root)
                .expect("under the root")
                .to_string_lossy()
                .into_owned();
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
            out.push((rel, text));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operator {
    pub ask_me_about: AskMeAbout,
    #[serde(default)]
    pub on: BTreeMap<Waits, Rule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waits {
    Question,
    Held,
    Merge,
    Check,
    GaveUp,
    Unanswered,
    TeamLeadBudget,
    NoRoom,
    WaitedTooLong,
    ConnectionsFailed,
    Stopped,
    Paused,
    Harness,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Approve,
    Deny,
    Answer(String),
    Leave,
}

impl Operator {
    pub fn read(path: &Path) -> Result<Operator, String> {
        let operator: Operator = read_toml(path)?;
        for (waits, rule) in &operator.on {
            let fits = match rule {
                Rule::Leave => true,
                Rule::Approve | Rule::Deny => matches!(waits, Waits::Held | Waits::Merge),
                Rule::Answer(_) => {
                    matches!(waits, Waits::Question | Waits::GaveUp | Waits::Unanswered)
                }
            };
            if !fits {
                return Err(format!(
                    "{}: {rule:?} is no answer to {waits:?}",
                    path.display()
                ));
            }
        }
        Ok(operator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_must_fit_what_it_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("operator.toml");
        std::fs::write(
            &path,
            "ask_me_about = \"high_risk_only\"\n[on]\nheld = { answer = \"yes\" }\n",
        )
        .unwrap();
        assert!(Operator::read(&path).unwrap_err().contains("no answer"));
        std::fs::write(
            &path,
            "ask_me_about = \"high_risk_only\"\n[on]\nheld = \"deny\"\nquestion = { answer = \"Go on.\" }\n",
        )
        .unwrap();
        let operator = Operator::read(&path).unwrap();
        assert_eq!(operator.on[&Waits::Held], Rule::Deny);
        assert_eq!(operator.on[&Waits::Question], Rule::Answer("Go on.".into()));
    }
}
