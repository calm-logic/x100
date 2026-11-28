//! A merge as the builder reviews it (R7), the same for the app and the terminal interface: what
//! it waits on, its checks and evidence from the fold, and the rows of one page of its diff with
//! the builder's comments under the lines they are on.

use x100_core::comment::{Comment, Said, Target};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::id::{ActionId, FileId, TaskId};
use x100_core::review::{
    Carries, CheckRun, CheckSpec, FileBody, FileStatus, LineKind, MergeDiff, MergeInto, TestOutcome,
};
use x100_core::task::TaskState;

use crate::words;

/// What a task's merge waits for, in words, while it waits for the builder or for its check;
/// `None` otherwise. A check's wait says since when it has held the merge.
pub fn waits(p: &ProjectState, task: TaskId) -> Option<String> {
    let view = p.merge_of(task)?;
    let into = into_words(p, task, view.into);
    match view.stage() {
        MergeStage::Held => Some(match again(p, task) {
            Some(why) => format!("Waits for your review again to merge {into}: {why}"),
            None => format!("Waits for your review to merge {into}"),
        }),
        MergeStage::CheckStuck => Some(format!(
            "Its check could not run, so it waits for you to merge {into}"
        )),
        MergeStage::Checking => Some(checking(view.since, &into)),
        _ => None,
    }
}

/// Why a held merge waits for the builder's review again, when an approval of it was spent:
/// "main moved 1 commit since you approved it, and the change differs from the one you read".
pub fn again(p: &ProjectState, task: TaskId) -> Option<String> {
    let view = p.merge_of(task)?;
    if view.stage() != MergeStage::Held {
        return None;
    }
    let r = view.remade?;
    let target = target(p, task);
    let moved = match r.moved {
        Some(1) => " 1 commit".to_owned(),
        Some(n) => format!(" {n} commits"),
        None => String::new(),
    };
    match r.carries {
        Carries::Same => None,
        Carries::Different => Some(format!(
            "{target} moved{moved} since you approved it, and the change differs from the one you \
             read"
        )),
        Carries::Unrecorded => Some(
            "your approval was given before x100 recorded which change an approval is of".into(),
        ),
    }
}

/// What task `task`'s merges go into, as a thing: "main", or "Tech's branch".
pub fn target(p: &ProjectState, task: TaskId) -> String {
    let into = match p
        .task(task)
        .and_then(|t| t.state.assignment())
        .map(|a| a.delegator)
    {
        Some(x100_core::party::Party::Agent(_)) => MergeInto::Branch,
        _ => MergeInto::Main,
    };
    let words = into_words(p, task, into);
    words.strip_prefix("into ").unwrap_or(&words).to_owned()
}

/// A merge its check holds: "Its check holds the merge into main, since 14:02".
fn checking(since: Option<x100_core::time::Timestamp>, into: &str) -> String {
    match since {
        Some(at) => format!(
            "Its check holds the merge {into}, since {}",
            words::moment(at)
        ),
        None => format!("Its check holds the merge {into}"),
    }
}

/// Where a report the chief made on a task of the builder's stands, for its card in the chat: a
/// report is done only once its work has merged into main.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// The chief reported the task failed.
    Failed,
    /// Its merge waits for the builder's review.
    Review,
    /// Its merge waits for the builder's review again: main moved since their approval, and the
    /// merge made again on it carries another change.
    ReviewAgain,
    /// Its merge waits for its check.
    Checking,
    /// Its check could not run: the builder decides.
    CheckStuck,
    /// Its merge is being made or landing.
    Merging,
    /// Its work did not merge: the builder sent it back, or it conflicted, and it went back to
    /// the chief.
    SentBack,
    /// Its check failed and the work went back to the chief.
    CheckFailed,
    /// Its work is on main.
    Done,
}

impl Card {
    pub fn words(self) -> &'static str {
        match self {
            Card::Failed => "Failed",
            Card::Review => "Reported \u{b7} waits for your review",
            Card::ReviewAgain => "Reported \u{b7} waits for your review again: main moved",
            Card::Checking => "Reported \u{b7} waits for its check",
            Card::CheckStuck => "Reported \u{b7} its check could not run",
            Card::Merging => "Reported \u{b7} merging",
            Card::SentBack => "Sent back",
            Card::CheckFailed => "Sent back \u{b7} its check failed",
            Card::Done => "Done",
        }
    }

    /// Whether the builder has something to do about it.
    pub fn asks(self) -> bool {
        matches!(self, Card::Review | Card::ReviewAgain | Card::CheckStuck)
    }
}

/// The card of the report at `seq` on `task`: what came of that report's merge, or where it
/// stands while the report is the task's latest.
pub fn card(p: &ProjectState, task: TaskId, seq: x100_core::event::Seq, failed: bool) -> Card {
    if failed {
        return Card::Failed;
    }
    let Some(rec) = p.task(task) else {
        return Card::Done;
    };
    // What the thread says after this report, up to the next one.
    let after = rec.thread.iter().filter(|e| e.seq > seq);
    let mut later = false;
    let mut check_failed = false;
    for e in after {
        match &e.said {
            Said::Report { .. } => {
                later = true;
                break;
            }
            Said::Check(run) if run.outcome.fails_the_work() => check_failed = true,
            _ => {}
        }
    }
    let back = if check_failed {
        Card::CheckFailed
    } else {
        Card::SentBack
    };
    if later {
        return back;
    }
    match &rec.state {
        TaskState::Done(..) => Card::Done,
        TaskState::Promoting(..) => match p.merge_of(task).map(|v| v.stage()) {
            Some(MergeStage::Held) => match p.merge_of(task).and_then(|v| v.remade) {
                Some(r) if r.carries == Carries::Different => Card::ReviewAgain,
                _ => Card::Review,
            },
            Some(MergeStage::Checking) => Card::Checking,
            Some(MergeStage::CheckStuck) => Card::CheckStuck,
            _ => Card::Merging,
        },
        _ => back,
    }
}

fn into_words(p: &ProjectState, task: TaskId, into: MergeInto) -> String {
    match into {
        MergeInto::Main => "into main".to_owned(),
        MergeInto::Branch => {
            let who = p
                .task(task)
                .and_then(|t| t.state.assignment())
                .and_then(|a| match a.delegator {
                    x100_core::party::Party::Agent(d) => p.agent(d).map(|r| r.role.clone()),
                    x100_core::party::Party::Builder => None,
                })
                .unwrap_or_else(|| "its delegator".into());
            format!("into {who}'s branch")
        }
    }
}

/// A run of the check, in words: "`cargo test` passed in 14m 2s".
pub fn check_words(run: &CheckRun) -> String {
    let how = if let Some(earlier) = &run.reused {
        format!(
            "passed: the same files passed at {}, so it was not run again",
            short(&earlier.0)
        )
    } else {
        format!("{} in {}", run.outcome.words(), words::duration(run.took))
    };
    format!("`{}` {how}", run.of.command)
}

/// One capability the builder may grant the check: its switch's label, and what turning it on lets
/// the code agents wrote reach. Said once for the app, the terminal and the builder's MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub label: &'static str,
    pub help: &'static str,
}

pub const GRANT_NETWORK: Grant = Grant {
    label: "Network",
    help: "The tests agents wrote can reach any host from this machine, without the proxy, so \
           these requests are not in the Log.",
};

pub const GRANT_NESTED_SANDBOX: Grant = Grant {
    label: "Nested sandbox",
    help: "The tests agents wrote can make user namespaces, so a test can make a sandbox inside \
           the check's. The check itself stays in its sandbox.",
};

pub const GRANT_BROWSER: Grant = Grant {
    label: "Browser",
    help: "The tests agents wrote can start the browser you name, whose folder the check is \
           shown read-only. It must start in a sandbox: Google Chrome, or Chromium from \
           Playwright, which `npx playwright install chromium` installs once. A snap's browser \
           cannot start in a sandbox.",
};

pub const GRANT_SESSION_BUS: Grant = Grant {
    label: "Session bus",
    help: "The check starts a session bus of its own inside its sandbox, for the tests agents \
           wrote. It is not your desktop's bus.",
};

/// Why no switch grants containers, said beside the switches.
pub const NO_CONTAINERS: &str = "No check is given containers: a container runtime's socket is \
     root on this machine. Tests that need them run only in your own runs and CI.";

/// What a check ran with beyond an agent's sandbox: "network, nested sandbox and browser", or
/// "nothing an agent's sandbox lacks".
pub fn grants_words(of: &CheckSpec) -> String {
    let mut on: Vec<&str> = Vec::new();
    if of.network == Some(true) {
        on.push("network");
    }
    if of.nested_sandbox {
        on.push("nested sandbox");
    }
    if of.browser.is_some() {
        on.push("browser");
    }
    if of.session_bus {
        on.push("session bus");
    }
    match on.as_slice() {
        [] => "nothing an agent's sandbox lacks".into(),
        [one] => (*one).into(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a run says about the tests agents' sandboxes cannot run: "Checked with network, nested
/// sandbox and browser: 41 tests that agents' sandboxes skip ran, 41 passed. Not checked here: 16
/// that need containers." Containers are named every time, so a pass is never read as covering
/// them.
pub fn host_words(run: &CheckRun) -> String {
    let mut tests: std::collections::BTreeMap<&str, TestOutcome> = Default::default();
    for t in &run.ran_host_only {
        let worst = tests.entry(t.test.as_str()).or_insert(TestOutcome::Passed);
        match (t.outcome, *worst) {
            (TestOutcome::Failed, _) => *worst = TestOutcome::Failed,
            (TestOutcome::Unreported, TestOutcome::Passed) => *worst = TestOutcome::Unreported,
            _ => {}
        }
    }
    let count = |o: TestOutcome| tests.values().filter(|v| **v == o).count();
    let ran = match tests.len() {
        0 => "no test that agents' sandboxes skip ran".to_owned(),
        n => {
            let mut parts = vec![format!(
                "{n} {} that agents' sandboxes skip ran",
                if n == 1 { "test" } else { "tests" }
            )];
            parts.push(format!("{} passed", count(TestOutcome::Passed)));
            if count(TestOutcome::Failed) > 0 {
                parts.push(format!("{} failed", count(TestOutcome::Failed)));
            }
            if count(TestOutcome::Unreported) > 0 {
                parts.push(format!(
                    "{} gave no result line",
                    count(TestOutcome::Unreported)
                ));
            }
            parts.join(", ")
        }
    };
    let mut needs: std::collections::BTreeMap<&str, usize> = Default::default();
    needs.insert("containers", 0);
    let mut seen = std::collections::BTreeSet::new();
    for s in &run.skipped {
        if seen.insert((s.test.as_str(), s.need.as_str())) {
            *needs.entry(s.need.as_str()).or_default() += 1;
        }
    }
    // Containers first, since no check is ever given them.
    let containers = needs.remove("containers").unwrap_or_default();
    let mut not = vec![match containers {
        0 => "tests that need containers, which no check is given".to_owned(),
        n => format!("{n} that need containers"),
    }];
    not.extend(
        needs
            .iter()
            .map(|(need, n)| format!("{n} that need {need}")),
    );
    format!(
        "Checked with {}: {ran}. Not checked here: {}.",
        grants_words(&run.of),
        not.join(", ")
    )
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(10)]
}

/// One check as the review shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckView {
    pub passed: bool,
    pub words: String,
    /// What it ran with and which tests that needs covered, as [`host_words`] says it.
    pub host: String,
    /// Its end, as the log keeps it.
    pub output: String,
    /// The project's file with the whole of it, and that file's name.
    pub log: Option<(FileId, String)>,
}

/// A task's merge as the review opens on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub task: TaskId,
    pub title: String,
    /// "Waits for your review to merge into main", or how far it is.
    pub status: String,
    /// The held merge's action, which Approve decides.
    pub held: Option<ActionId>,
    /// Send back is open: the merge waits for the builder.
    pub can_send_back: bool,
    /// Check again is open: its check could not run.
    pub can_check_again: bool,
    /// The project's check runs on this merge, newest last; empty when no check applies.
    pub checks: Vec<CheckView>,
    /// The recordings in the task's thread and under it.
    pub evidence: Vec<(FileId, String)>,
    /// The report the merge carries.
    pub report: Option<String>,
}

impl Review {
    /// `None` unless the task is being merged.
    pub fn read(p: &ProjectState, task: TaskId) -> Option<Review> {
        let view = p.merge_of(task)?;
        let rec = p.task(task)?;
        let stage = view.stage();
        let into = into_words(p, task, view.into);
        let status = match stage {
            MergeStage::Held => match again(p, task) {
                Some(why) => format!("Waits for your review again to merge {into}: {why}"),
                None => format!("Waits for your review to merge {into}"),
            },
            MergeStage::CheckStuck => {
                format!("Its check could not run; it waits for you to merge {into}")
            }
            MergeStage::Checking => checking(view.since, &into),
            MergeStage::Preparing | MergeStage::Ruling | MergeStage::Remade => {
                format!("Being made ready to merge {into}")
            }
            MergeStage::Landing => format!("Merging {into}"),
        };
        let checks = rec
            .thread
            .iter()
            .filter_map(|e| match &e.said {
                Said::Check(run) => Some(CheckView {
                    passed: run.outcome.passed(),
                    words: check_words(run),
                    host: host_words(run),
                    output: run.output.clone(),
                    log: run
                        .log
                        .and_then(|id| Some((id, p.file(id)?.file.name.clone()))),
                }),
                _ => None,
            })
            .collect();
        let mut evidence = Vec::new();
        let mut stack = vec![task];
        while let Some(t) = stack.pop() {
            if let Some(r) = p.task(t) {
                for e in &r.thread {
                    if let Said::Evidence { file, .. } = e.said
                        && let Some(f) = p.file(file)
                    {
                        evidence.push((file, f.file.name.clone()));
                    }
                }
                stack.extend(r.children.iter().rev());
            }
        }
        let report = match &rec.state {
            x100_core::task::TaskState::Promoting(_, r) => Some(r.summary.clone()),
            _ => None,
        };
        Some(Review {
            task,
            title: rec.task.title.clone(),
            status,
            held: (stage == MergeStage::Held)
                .then(|| view.action.map(|a| a.action.id))
                .flatten(),
            can_send_back: matches!(stage, MergeStage::Held | MergeStage::CheckStuck),
            can_check_again: stage == MergeStage::CheckStuck,
            checks,
            evidence,
            report,
        })
    }
}

/// One row of a page of a merge's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A file's heading: its path, what happened to it, its counts, and why its lines are not
    /// shown, if they are not.
    File {
        path: String,
        status: String,
        counts: String,
        note: Option<String>,
    },
    /// Where a hunk starts in the file, and what git names it by.
    Hunk { header: String },
    Line {
        path: String,
        kind: LineKind,
        old: Option<u32>,
        new: Option<u32>,
        text: String,
    },
    /// A comment of the builder's, under the line it is on, or under its file's heading when that
    /// line has moved or gone since.
    Comment {
        who: String,
        /// The builder's own, rather than an agent's answer.
        mine: bool,
        body: String,
        /// Why it is not on a line here: "on line 12 of an earlier version: `<p>Fernleaf</p>`".
        moved: Option<String>,
    },
}

/// The rows of one page of `diff`, with the line comments of `task`'s thread placed: under their
/// line when it is in this diff as commented, a removed line among the removed, under the same
/// text in that file when the merge was made again and the line moved, and under the file's
/// heading, with what the line read, when it has gone. The answers to each, from the agent that
/// wrote the line or anyone else, follow it.
pub fn rows(p: &ProjectState, diff: &MergeDiff) -> Vec<Row> {
    let all: Vec<&Comment> = p
        .thread(Target::Task(diff.task))
        .map(|t| t.iter().filter_map(|e| e.comment()).collect())
        .unwrap_or_default();
    let comments: Vec<&Comment> = all.iter().copied().filter(|c| c.at.is_some()).collect();
    let answers = |c: &Comment| -> Vec<&Comment> {
        all.iter()
            .copied()
            .filter(|a| a.in_reply_to == Some(c.id))
            .collect()
    };
    let who = |c: &Comment| match c.by {
        x100_core::party::Party::Builder => "You".to_owned(),
        x100_core::party::Party::Agent(a) => {
            p.agent(a).map_or("An agent".into(), |r| r.role.clone())
        }
    };
    let mut out = Vec::new();
    for f in &diff.files {
        let changed = diff.changed.iter().find(|c| c.path == f.path);
        let counts = match changed.and_then(|c| c.added.zip(c.removed)) {
            Some((a, r)) => format!("+{a} \u{2212}{r}"),
            None => "binary".to_owned(),
        };
        let status = match f.status {
            FileStatus::Added => "added".to_owned(),
            FileStatus::Modified => "changed".to_owned(),
            FileStatus::Deleted => "removed".to_owned(),
            FileStatus::Renamed => format!(
                "renamed from {}",
                f.old_path.as_deref().unwrap_or("another path")
            ),
        };
        let note = match &f.body {
            FileBody::Hunks(_) => None,
            FileBody::Binary => Some("A binary file: not shown.".to_owned()),
            FileBody::TooLarge { lines } => Some(format!(
                "Too large to show: {lines} changed lines. Read it in the repository."
            )),
            FileBody::Generated { lines } => Some(format!(
                "Generated by a tool: {lines} changed lines, not shown."
            )),
            FileBody::Nothing => Some("No line changed.".to_owned()),
        };
        out.push(Row::File {
            path: f.path.clone(),
            status,
            counts,
            note,
        });
        let here: Vec<&&Comment> = comments
            .iter()
            .filter(|c| c.at.as_ref().is_some_and(|l| l.file == f.path))
            .collect();
        // Each line a comment can be on: kept and added lines by their number in the merge,
        // removed ones by their number before it.
        let lines: Vec<(bool, Option<u32>, &str)> = match &f.body {
            FileBody::Hunks(h) => h
                .iter()
                .flat_map(|h| h.lines.iter())
                .map(|l| match l.kind {
                    LineKind::Removed => (true, l.old, l.text.as_str()),
                    _ => (false, l.new, l.text.as_str()),
                })
                .collect(),
            _ => Vec::new(),
        };
        // Where each comment shows: its line in this commit, or the same text, or the heading.
        let mut placed: Vec<((bool, u32), &Comment, Option<String>)> = Vec::new();
        for c in &here {
            let l = c.at.as_ref().expect("filtered on a line");
            let removed = l.removed.is_some();
            let earlier = format!(
                "on {}line {} of an earlier version: `{}`",
                if removed { "removed " } else { "" },
                l.line,
                l.text.trim()
            );
            let side = |(r, n, _): &&(bool, Option<u32>, &str)| *r == removed && n.is_some();
            if l.commit == diff.commit
                && lines
                    .iter()
                    .filter(side)
                    .any(|(_, n, _)| *n == Some(l.line))
            {
                placed.push(((removed, l.line), c, None));
            } else if let Some(n) = lines
                .iter()
                .filter(side)
                .find(|(_, _, t)| *t == l.text)
                .and_then(|(_, n, _)| *n)
            {
                placed.push((
                    (removed, n),
                    c,
                    Some(format!("moved here; it was {earlier}")),
                ));
            } else {
                out.push(Row::Comment {
                    who: who(c),
                    mine: c.by == x100_core::party::Party::Builder,
                    body: c.body.clone(),
                    moved: Some(earlier),
                });
                out.extend(answers(c).into_iter().map(|a| Row::Comment {
                    who: who(a),
                    mine: a.by == x100_core::party::Party::Builder,
                    body: a.body.clone(),
                    moved: None,
                }));
            }
        }
        if let FileBody::Hunks(hunks) = &f.body {
            for h in hunks {
                out.push(Row::Hunk {
                    header: format!(
                        "@@ \u{2212}{} +{} @@ {}",
                        h.old_start, h.new_start, h.header
                    )
                    .trim_end()
                    .to_owned(),
                });
                for l in &h.lines {
                    out.push(Row::Line {
                        path: f.path.clone(),
                        kind: l.kind,
                        old: l.old,
                        new: l.new,
                        text: l.text.clone(),
                    });
                    let key = match l.kind {
                        LineKind::Removed => l.old.map(|n| (true, n)),
                        _ => l.new.map(|n| (false, n)),
                    };
                    for (_, c, moved) in placed.iter().filter(|(k, ..)| Some(*k) == key) {
                        out.push(Row::Comment {
                            who: who(c),
                            mine: c.by == x100_core::party::Party::Builder,
                            body: c.body.clone(),
                            moved: moved.clone(),
                        });
                        out.extend(answers(c).into_iter().map(|a| Row::Comment {
                            who: who(a),
                            mine: a.by == x100_core::party::Party::Builder,
                            body: a.body.clone(),
                            moved: None,
                        }));
                    }
                }
            }
        }
    }
    out
}

/// The diff's whole list of files, in words, for the review's heading: "3 files, +40 −2, page 1
/// of 2".
pub fn summary(diff: &MergeDiff) -> String {
    let (a, r) = diff.changed.iter().fold((0u32, 0u32), |(a, r), c| {
        (a + c.added.unwrap_or(0), r + c.removed.unwrap_or(0))
    });
    let files = match diff.changed.len() {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let page = if diff.pages > 1 {
        format!(", page {} of {}", diff.page + 1, diff.pages)
    } else {
        String::new()
    };
    format!("{files}, +{a} \u{2212}{r}{page}")
}

/// The most rows one line of a diff takes before the rest waits behind a row that shows it all,
/// so a minified bundle on one line, in a file not named or marked generated, fills neither the
/// page nor the time it takes to draw it.
pub const LINE_ROWS: usize = 12;

/// One line of a diff cut into rows of at most `width` characters, each ending after the last
/// space that fits where it has one, so the end of a long line is read under its start. Unless
/// `all`, at most [`LINE_ROWS`] rows; and how many characters those leave unshown.
pub fn wrap(text: &str, width: usize, all: bool) -> (Vec<String>, usize) {
    let width = width.max(1);
    let chars: Vec<char> = text.chars().collect();
    let mut rows = Vec::new();
    let mut at = 0;
    loop {
        if !all && rows.len() == LINE_ROWS {
            return (rows, chars.len() - at);
        }
        let rest = &chars[at..];
        if rest.len() <= width {
            rows.push(rest.iter().collect());
            return (rows, 0);
        }
        let cut = match rest[..width].iter().rposition(|c| *c == ' ') {
            Some(space) if space > 0 => space + 1,
            _ => width,
        };
        rows.push(rest[..cut].iter().collect());
        at += cut;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_wraps_under_itself_and_a_longer_one_waits_to_be_shown_all() {
        let prose = "Vegetables from the valley, every Saturday, picked that morning.";
        let (rows, hidden) = wrap(prose, 24, false);
        assert_eq!(
            rows,
            [
                "Vegetables from the ",
                "valley, every Saturday, ",
                "picked that morning."
            ]
        );
        assert_eq!((rows.concat(), hidden), (prose.to_owned(), 0));
        assert!(rows.iter().all(|r| r.chars().count() <= 24));

        let bundle = "x".repeat(5_000);
        let (rows, hidden) = wrap(&bundle, 70, false);
        assert_eq!(rows.len(), LINE_ROWS);
        assert!(rows.iter().all(|r| r.len() == 70));
        assert_eq!(hidden, 5_000 - 70 * LINE_ROWS);
        let (rows, hidden) = wrap(&bundle, 70, true);
        assert_eq!((rows.len(), hidden), (5_000_usize.div_ceil(70), 0));
        assert_eq!(rows.concat(), bundle);

        assert_eq!(wrap("", 10, false), (vec![String::new()], 0));
        assert_eq!(wrap("short", 10, false), (vec!["short".to_owned()], 0));
    }
}
