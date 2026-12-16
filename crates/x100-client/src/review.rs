use x100_core::comment::{Comment, Said, Target};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::id::{ActionId, FileId, TaskId};
use x100_core::repo_file::CREDENTIAL_REFUSAL;
use x100_core::review::{
    Carries, Changed, CheckRun, DiffLine, FileBody, FileDiff, FileStatus, Hunk, LineKind, MergeDiff,
};
use x100_core::task::TaskState;
use x100_proto::ChangeTotal;

use crate::words;

pub fn waits(p: &ProjectState, task: TaskId) -> Option<String> {
    let view = p.task_merge(task)?;
    let into = INTO.to_owned();
    match view.stage() {
        MergeStage::Held => {
            let checked = check_passed(p, task);
            Some(match again(p, task) {
                Some(why) => format!("Waits for your review again to merge {into}: {why}{checked}"),
                None => format!("Waits for your review to merge {into}{checked}"),
            })
        }
        MergeStage::CheckStuck => Some(format!(
            "Its check could not run, so it waits for you to merge {into}"
        )),
        MergeStage::Checking => Some(checking(view.since, &into)),
        _ => None,
    }
}

pub fn check_passed(p: &ProjectState, task: TaskId) -> &'static str {
    p.task_merge(task)
        .and_then(|v| v.checked)
        .filter(|r| r.outcome.passed())
        .map_or("", |_| ", and its check passed")
}

pub fn again(p: &ProjectState, task: TaskId) -> Option<String> {
    let view = p.task_merge(task)?;
    if view.stage() != MergeStage::Held {
        return None;
    }
    let r = view.remade?;
    let target = TARGET;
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
    }
}

pub const TARGET: &str = "main";

fn checking(since: Option<x100_core::time::Timestamp>, into: &str) -> String {
    match since {
        Some(at) => format!(
            "Its check holds the merge {into}, since {}",
            words::moment(at)
        ),
        None => format!("Its check holds the merge {into}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Failed,
    Review,
    ReviewAgain,
    Checking,
    CheckStuck,
    Merging,
    SentBack,
    CheckFailed,
    Done,
    Discarded,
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
            Card::Discarded => "Discarded \u{b7} not merged",
        }
    }

    pub fn asks(self) -> bool {
        matches!(self, Card::Review | Card::ReviewAgain | Card::CheckStuck)
    }
}

pub fn card(p: &ProjectState, task: TaskId, seq: x100_core::event::Seq, failed: bool) -> Card {
    if failed {
        return Card::Failed;
    }
    let Some(rec) = p.task(task) else {
        return Card::Done;
    };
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
        TaskState::PersonDone { .. } | TaskState::Done(..) => Card::Done,
        TaskState::Cancelled(..) => Card::Discarded,
        s if s.approved() => match p.task_merge(task).map(|v| v.stage()) {
            Some(MergeStage::Held) => match p.task_merge(task).and_then(|v| v.remade) {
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

const INTO: &str = "into main";

pub(crate) fn check_words(run: &CheckRun) -> String {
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

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(10)]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckView {
    pub passed: bool,
    pub words: String,
    pub output: String,
    pub log: Option<(FileId, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub task: TaskId,
    pub title: String,
    pub status: String,
    pub held: Option<ActionId>,
    pub can_send_back: bool,
    pub can_check_again: bool,
    pub checks: Vec<CheckView>,
    pub evidence: Vec<(FileId, String)>,
    pub report: Option<String>,
}

impl Review {
    pub fn read(p: &ProjectState, task: TaskId) -> Option<Review> {
        let view = p.task_merge(task)?;
        let rec = p.task(task)?;
        let stage = view.stage();
        let into = INTO.to_owned();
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
            MergeStage::Landing => "Landing on main".to_owned(),
        };
        let checks = rec
            .thread
            .iter()
            .filter_map(|e| match &e.said {
                Said::Check(run) => Some(CheckView {
                    passed: run.outcome.passed(),
                    words: check_words(run),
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
            x100_core::task::TaskState::InReview(_, r, x100_core::task::ReviewState::Approved) => {
                Some(r.summary.clone())
            }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    File {
        path: String,
        status: String,
        counts: String,
        note: Option<String>,
    },
    Hunk {
        header: String,
    },
    Line {
        path: String,
        kind: LineKind,
        old: Option<u32>,
        new: Option<u32>,
        text: String,
    },
    Comment {
        who: String,
        mine: bool,
        body: String,
        moved: Option<String>,
    },
}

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
            p.agent(a).map_or("An agent".into(), |r| r.name.clone())
        }
    };
    let mut out = Vec::new();
    for f in &diff.files {
        out.push(file_row(&diff.changed, f));
        let here: Vec<&&Comment> = comments
            .iter()
            .filter(|c| c.at.as_ref().is_some_and(|l| l.file == f.path))
            .collect();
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
                out.push(hunk_row(h));
                for l in &h.lines {
                    out.push(line_row(&f.path, l));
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

pub fn change_rows(changed: &[Changed], files: &[FileDiff]) -> Vec<Row> {
    let mut out = Vec::new();
    for f in files {
        out.push(file_row(changed, f));
        let FileBody::Hunks(hunks) = &f.body else {
            continue;
        };
        for h in hunks {
            out.push(hunk_row(h));
            out.extend(h.lines.iter().map(|l| line_row(&f.path, l)));
        }
    }
    out
}

fn file_row(changed: &[Changed], f: &FileDiff) -> Row {
    let changed = changed.iter().find(|c| c.path == f.path);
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
        FileBody::Credentials => Some(format!("{CREDENTIAL_REFUSAL}.")),
        FileBody::Nothing => Some("No line changed.".to_owned()),
    };
    Row::File {
        path: f.path.clone(),
        status,
        counts: changed.map_or_else(|| "binary".to_owned(), counts),
        note,
    }
}

pub fn counts(c: &Changed) -> String {
    match c.added.zip(c.removed) {
        Some((a, r)) => format!("+{a} \u{2212}{r}"),
        None => "binary".to_owned(),
    }
}

fn hunk_row(h: &Hunk) -> Row {
    let header = format!(
        "@@ \u{2212}{} +{} @@ {}",
        h.old_start, h.new_start, h.header
    );
    Row::Hunk {
        header: header.trim_end().to_owned(),
    }
}

fn line_row(path: &str, l: &DiffLine) -> Row {
    Row::Line {
        path: path.to_owned(),
        kind: l.kind,
        old: l.old,
        new: l.new,
        text: l.text.clone(),
    }
}

pub fn summary(diff: &MergeDiff) -> String {
    let lines = |n: Option<u32>| u64::from(n.unwrap_or(0));
    total(
        ChangeTotal {
            files: diff.changed.len(),
            added: diff.changed.iter().map(|c| lines(c.added)).sum(),
            removed: diff.changed.iter().map(|c| lines(c.removed)).sum(),
        },
        diff.page,
        diff.pages,
    )
}

pub fn total(of: ChangeTotal, page: usize, pages: usize) -> String {
    let files = match of.files {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let page = if pages > 1 {
        format!(", page {} of {pages}", page + 1)
    } else {
        String::new()
    };
    format!("{files}, +{} \u{2212}{}{page}", of.added, of.removed)
}

pub const LINE_ROWS: usize = 12;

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
    fn a_commits_files_become_rows_with_their_lines_or_why_none_are_shown() {
        let changed = |path: &str, lines: Option<u32>| Changed {
            path: path.into(),
            old_path: None,
            status: FileStatus::Modified,
            added: lines,
            removed: lines,
            page: 0,
        };
        let file = |path: &str, body: FileBody| FileDiff {
            path: path.into(),
            old_path: None,
            status: FileStatus::Modified,
            body,
        };
        let hunk = Hunk {
            old_start: 3,
            new_start: 3,
            header: "fn main".into(),
            lines: vec![DiffLine {
                kind: LineKind::Added,
                old: None,
                new: Some(3),
                text: "new".into(),
            }],
        };
        let rows = change_rows(
            &[
                changed("a.rs", Some(1)),
                changed("web/.env", Some(2)),
                changed("logo.png", None),
            ],
            &[
                file("a.rs", FileBody::Hunks(vec![hunk])),
                file("web/.env", FileBody::Credentials),
                file("logo.png", FileBody::Binary),
            ],
        );
        let head = |path: &str, counts: &str, note: Option<String>| Row::File {
            path: path.into(),
            status: "changed".into(),
            counts: counts.into(),
            note,
        };
        assert_eq!(
            rows,
            [
                head("a.rs", "+1 \u{2212}1", None),
                Row::Hunk {
                    header: "@@ \u{2212}3 +3 @@ fn main".into(),
                },
                Row::Line {
                    path: "a.rs".into(),
                    kind: LineKind::Added,
                    old: None,
                    new: Some(3),
                    text: "new".into(),
                },
                head(
                    "web/.env",
                    "+2 \u{2212}2",
                    Some(format!("{CREDENTIAL_REFUSAL}.")),
                ),
                head(
                    "logo.png",
                    "binary",
                    Some("A binary file: not shown.".into()),
                ),
            ]
        );
        let all = ChangeTotal {
            files: 3,
            added: 3,
            removed: 3,
        };
        assert_eq!(total(all, 0, 1), "3 files, +3 \u{2212}3");
        assert_eq!(total(all, 1, 4), "3 files, +3 \u{2212}3, page 2 of 4");
    }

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
