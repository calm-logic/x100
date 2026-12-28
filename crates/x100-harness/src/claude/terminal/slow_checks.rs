use std::collections::HashMap;
use std::time::Duration;

const SLOW: Duration = Duration::from_secs(30);
const SEPARATORS: &[char] = &[';', '|', '&', '\n', '(', ')'];
const WRAPPERS: &[&str] = &["timeout", "nice", "time", "env", "exec", "nohup"];
const INTERPRETERS: &[&str] = &[
    "node", "deno", "bun", "tsx", "python", "python3", "ruby", "perl", "bash", "sh", "zsh",
];
const SCRIPTS: &[&str] = &[
    "js", "mjs", "cjs", "ts", "mts", "tsx", "py", "rb", "pl", "sh",
];

#[derive(Debug, Default, Clone, Copy)]
struct Spent {
    runs: u32,
    total: Duration,
}

#[derive(Debug, Default)]
pub(super) struct SlowChecks {
    spent: HashMap<String, Spent>,
    untold: Option<String>,
}

impl SlowChecks {
    pub fn ran(&mut self, command: &str, took: Duration) {
        if took < SLOW {
            return;
        }
        let checks = checks_in(command);
        for check in &checks {
            let spent = self.spent.entry(check.clone()).or_default();
            spent.runs += 1;
            spent.total += took;
        }
        let repeated = checks
            .into_iter()
            .map(|check| (self.spent[&check], check))
            .filter(|(spent, _)| spent.runs > 1)
            .max_by_key(|(spent, _)| spent.total);
        if let Some((spent, check)) = repeated {
            self.untold = Some(line(&check, spent));
        }
    }

    pub fn tell(&mut self) -> Option<String> {
        self.untold.take()
    }
}

fn line(check: &str, spent: Spent) -> String {
    let seconds = spent.total.as_secs();
    format!(
        "x100 timed this: `{check}` has now taken {} min {} s in {} runs. While you work on a fix, \
         run only the cases that show it. Run all of them once more when you are done.",
        seconds / 60,
        seconds % 60,
        spent.runs
    )
}

fn checks_in(command: &str) -> Vec<String> {
    let mut scripts: Vec<String> = command.split(SEPARATORS).filter_map(script_run).collect();
    scripts.sort();
    scripts.dedup();
    if scripts.is_empty() {
        return vec![super::protocol::clipped(command.trim())];
    }
    scripts
}

fn script_run(part: &str) -> Option<String> {
    let mut words = part
        .split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']))
        .skip_while(|w| goes_before_a_program(w));
    let program = words.next()?;
    if let Some(script) = script_name(program) {
        return Some(script);
    }
    INTERPRETERS
        .contains(&program)
        .then(|| words.find(|w| !w.starts_with('-')))
        .flatten()
        .and_then(script_name)
}

fn goes_before_a_program(word: &str) -> bool {
    WRAPPERS.contains(&word)
        || word.starts_with('-')
        || word.contains('=')
        || word.starts_with(|c: char| c.is_ascii_digit())
}

fn script_name(word: &str) -> Option<String> {
    let name = word.rsplit('/').next()?;
    let (stem, ending) = name.rsplit_once('.')?;
    (!stem.is_empty() && SCRIPTS.contains(&ending)).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(checks: &mut SlowChecks, command: &str, seconds: u64) -> Option<String> {
        checks.ran(command, Duration::from_secs(seconds));
        checks.tell()
    }

    #[test]
    fn a_slow_script_run_again_is_told_its_total_each_time() {
        let mut c = SlowChecks::default();
        assert_eq!(runs(&mut c, "node /tmp/t/check.js", 132), None);
        let second = runs(&mut c, "cd /tmp/t && node check.js 'logo' 2>&1 | tail", 59).unwrap();
        assert!(
            second.contains("`check.js` has now taken 3 min 11 s in 2 runs"),
            "{second}"
        );
        let third = runs(&mut c, "node make.mjs; node check.js; cp a.js b.js", 60).unwrap();
        assert!(
            third.contains("`check.js` has now taken 4 min 11 s in 3 runs"),
            "{third}"
        );
        assert_eq!(c.tell(), None);
    }

    #[test]
    fn quick_runs_and_single_runs_are_told_nothing() {
        let mut c = SlowChecks::default();
        for _ in 0..5 {
            assert_eq!(runs(&mut c, "node check.js", 29), None);
        }
        assert_eq!(runs(&mut c, "node check.js", 40), None);
        assert_eq!(runs(&mut c, "node other.js", 40), None);
    }

    #[test]
    fn a_command_without_a_script_counts_only_when_it_is_the_same_again() {
        let mut c = SlowChecks::default();
        assert_eq!(runs(&mut c, "cargo test -p one", 90), None);
        assert_eq!(runs(&mut c, "cargo test -p two", 90), None);
        let again = runs(&mut c, "cargo test -p one", 90).unwrap();
        assert!(again.contains("`cargo test -p one` has now taken 3 min 0 s in 2 runs"));
    }

    #[test]
    fn only_a_script_that_is_run_counts_as_one() {
        for (command, scripts) in [
            ("timeout 550 node check.js", vec!["check.js"]),
            ("CI=1 nice -n 10 scripts/test.sh -p x", vec!["test.sh"]),
            (
                "(python3 -u /tmp/a.py; bash b.sh) 2>&1",
                vec!["a.py", "b.sh"],
            ),
            ("cat check.js && node run.js", vec!["run.js"]),
        ] {
            assert_eq!(checks_in(command), scripts, "{command}");
        }
        assert_eq!(checks_in("cp a.js b.js"), ["cp a.js b.js"]);
    }
}
