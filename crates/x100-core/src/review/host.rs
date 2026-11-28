//! What a check run says about the tests that need the host: read from what it printed.
//!
//! The tests' skip rule (`crates/x100-sandbox/tests/common/available.rs`) prints a line for each
//! capability a test asks for: `USES <test>: <need>` when the machine has it, and
//! `SKIPPED <test>: needs <need>, ...` when it does not and `X100_SKIP` names it. A check run with
//! `-- --show-output` keeps those lines in its output beside libtest's `test <name> ... ok` and
//! `... FAILED`, so the daemon can say which tests ran only because the builder granted what they
//! need, how each went, and which were still passed over.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// A test that used a capability the builder granted the check and agents' sandboxes lack.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HostTest {
    pub test: String,
    pub need: String,
    pub outcome: TestOutcome,
}

/// A test that printed `SKIPPED`, with what it needed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkippedTest {
    pub test: String,
    pub need: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestOutcome {
    Passed,
    Failed,
    /// Its result line was not in the output: the run was stopped, or its binary ended first.
    Unreported,
}

/// One test binary's part of the output, as cargo starts each with a `Running` line.
#[derive(Default)]
struct Section {
    /// The binary's name without cargo's hash, for a test with no harness of its own, whose
    /// lines name it.
    binary: Option<String>,
    results: BTreeMap<String, TestOutcome>,
    uses: Vec<(String, String)>,
    skipped: Vec<(String, String)>,
    /// Cargo said the binary failed.
    failed: bool,
}

/// The tests in `output` that used one of `granted`, each with its outcome, and every test that
/// was skipped, in the order they were printed.
pub fn host_tests(output: &str, granted: &[&str]) -> (Vec<HostTest>, Vec<SkippedTest>) {
    let mut sections = vec![Section::default()];
    for line in output.lines() {
        let line = line.trim_end();
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("Running ")
            .or_else(|| trimmed.strip_prefix("Doc-tests "))
        {
            sections.push(Section {
                binary: binary_name(rest),
                ..Section::default()
            });
            continue;
        }
        let here = sections.last_mut().expect("one section at least");
        if trimmed.starts_with("error: test failed") {
            here.failed = true;
        } else if let Some(rest) = line.strip_prefix("USES ") {
            if let Some((test, need)) = rest.split_once(": ") {
                here.uses.push((test.to_owned(), need.trim().to_owned()));
            }
        } else if let Some(rest) = line.strip_prefix("SKIPPED ") {
            if let Some((test, why)) = rest.split_once(": ") {
                let need = why.strip_prefix("needs ").unwrap_or(why);
                let need = need.split(',').next().unwrap_or(need).trim();
                here.skipped.push((test.to_owned(), need.to_owned()));
            }
        } else if let Some(rest) = line.strip_prefix("test ") {
            let outcome = if rest.ends_with(" ... ok") {
                Some((rest.trim_end_matches(" ... ok"), TestOutcome::Passed))
            } else if rest.ends_with(" ... FAILED") {
                Some((rest.trim_end_matches(" ... FAILED"), TestOutcome::Failed))
            } else {
                None
            };
            if let Some((name, outcome)) = outcome {
                here.results.insert(name.to_owned(), outcome);
            }
        }
    }
    let mut ran = Vec::new();
    let mut skipped = Vec::new();
    for s in &sections {
        let mut seen = BTreeSet::new();
        for (test, need) in &s.uses {
            if !granted.contains(&need.as_str()) || !seen.insert((test, need)) {
                continue;
            }
            let outcome = s.results.get(test).copied().unwrap_or_else(|| {
                // A binary with no harness of its own prints no result line: cargo's own says
                // whether it failed.
                if s.binary.as_deref() == Some(test.as_str()) {
                    if s.failed {
                        TestOutcome::Failed
                    } else {
                        TestOutcome::Passed
                    }
                } else {
                    TestOutcome::Unreported
                }
            });
            ran.push(HostTest {
                test: test.clone(),
                need: need.clone(),
                outcome,
            });
        }
        let mut seen = BTreeSet::new();
        for (test, need) in &s.skipped {
            if seen.insert((test, need)) {
                skipped.push(SkippedTest {
                    test: test.clone(),
                    need: need.clone(),
                });
            }
        }
    }
    (ran, skipped)
}

/// `desktop_off` from `tests/desktop_off.rs (target/debug/deps/desktop_off-0123456789abcdef)`.
fn binary_name(running: &str) -> Option<String> {
    let path = running.rsplit_once('(')?.1.trim_end_matches(')');
    let file = path.rsplit('/').next()?;
    let (name, hash) = file.rsplit_once('-')?;
    hash.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "\
   Compiling x100-sandbox v0.1.0
     Running tests/contract.rs (target/debug/deps/contract-0123456789abcdef)

running 3 tests
test bubblewrap::contained ... ok
test bubblewrap::a_served_port_is_reachable ... FAILED
test container::contained ... ok

successes:

---- bubblewrap::contained stdout ----
USES bubblewrap::contained: bubblewrap
USES bubblewrap::contained: bubblewrap
---- container::contained stdout ----
SKIPPED container::contained: needs containers, which X100_SKIP names: docker does not work

failures:

---- bubblewrap::a_served_port_is_reachable stdout ----
USES bubblewrap::a_served_port_is_reachable: bubblewrap
USES bubblewrap::a_served_port_is_reachable: claude
thread 'bubblewrap::a_served_port_is_reachable' panicked at tests/contract.rs:1:1:

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
error: test failed, to rerun pass `-p x100-sandbox --test contract`
     Running tests/desktop_off.rs (target/debug/deps/desktop_off-fedcba9876543210)
USES desktop_off: session-bus
     Running tests/evidence.rs (target/debug/deps/evidence-00112233aabbccdd)

running 1 test
test a_recorded_page_shows_in_files ... ok

successes:

---- a_recorded_page_shows_in_files stdout ----
USES a_recorded_page_shows_in_files: browser
USES a_recorded_page_shows_in_files: sandbox
";

    #[test]
    fn a_test_that_used_a_grant_is_listed_with_its_result_and_a_skip_with_its_need() {
        let (ran, skipped) = host_tests(OUTPUT, &["sandbox", "bubblewrap", "session-bus"]);
        let ran: Vec<(&str, &str, TestOutcome)> = ran
            .iter()
            .map(|t| (t.test.as_str(), t.need.as_str(), t.outcome))
            .collect();
        assert_eq!(
            ran,
            [
                ("bubblewrap::contained", "bubblewrap", TestOutcome::Passed),
                (
                    "bubblewrap::a_served_port_is_reachable",
                    "bubblewrap",
                    TestOutcome::Failed
                ),
                // No harness of its own, and cargo did not say it failed.
                ("desktop_off", "session-bus", TestOutcome::Passed),
                // A browser was not granted, so only what was is listed.
                (
                    "a_recorded_page_shows_in_files",
                    "sandbox",
                    TestOutcome::Passed
                ),
            ]
        );
        assert_eq!(
            skipped,
            [SkippedTest {
                test: "container::contained".into(),
                need: "containers".into()
            }]
        );
    }

    #[test]
    fn a_use_without_a_result_line_is_unreported_and_nothing_granted_lists_nothing() {
        let cut =
            "     Running tests/a.rs (target/debug/deps/a-0123456789abcdef)\nUSES slow: browser\n";
        let (ran, _) = host_tests(cut, &["browser"]);
        assert_eq!(ran[0].outcome, TestOutcome::Unreported);
        let (ran, skipped) = host_tests(OUTPUT, &[]);
        assert!(ran.is_empty());
        assert_eq!(skipped.len(), 1);
    }
}
