//! Review before merge (R7): which merges wait for the builder, the check command that must pass
//! before a merge, what one run of it gave, and a merge's diff as the builder reads it.
//!
//! A merge is made ready off to the side before it lands: the daemon merges the work into a copy
//! of what it goes into, so the commit it would put there exists before anything moves (the
//! log's `MergePrepared`). The check runs on that commit's files, the builder reads its diff
//! against the commit it was made on, and landing it moves the target to exactly that commit.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::AskMeAbout;
use crate::git::CommitId;
use crate::id::{FileId, TaskId};

/// A project's review settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Review {
    /// Whether each landing waits for the builder's review. `None` follows "Ask me about" until
    /// the builder chooses.
    #[serde(default)]
    pub merges: Option<bool>,
    /// The command that must pass before every landing.
    #[serde(default)]
    pub check: Option<CheckCommand>,
}

impl Review {
    /// Whether a landing waits for the builder: their choice, or what "Ask me about" gives. Every
    /// accepted task lands on main (owner, 2026-12-01), so one answer holds for every landing.
    pub fn holds(&self, level: AskMeAbout) -> bool {
        self.merges.unwrap_or(match level {
            AskMeAbout::Nothing | AskMeAbout::HighRiskOnly => false,
            AskMeAbout::MediumAndUp | AskMeAbout::EveryDecision => true,
        })
    }
}

/// The longest a check may be given.
pub(crate) const MAX_CHECK: Duration = Duration::from_secs(6 * 3600);
/// The limit a check gets unless the builder sets another: room for a long test suite.
pub const DEFAULT_CHECK_LIMIT: Duration = Duration::from_secs(30 * 60);

/// The project's check command: run by `/bin/sh -c` in a sandbox of its own on the files a merge
/// would produce, before every landing. It passes when it exits 0.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckCommand {
    pub command: String,
    /// Where it runs, relative to the root of the files. Empty for the root.
    #[serde(default)]
    pub dir: PathBuf,
    /// How long it may run before it is stopped and the builder told.
    pub limit: Duration,
    /// Whether it has the network, which installing dependencies needs. Off unless the builder
    /// turns it on.
    #[serde(default)]
    pub network: bool,
}

impl CheckCommand {
    /// Why the builder's check command cannot be used, in words for the builder. Checked where it
    /// comes in; the log holds only commands that passed.
    pub fn check(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("the check needs a command".into());
        }
        if self.command.contains('\0') {
            return Err("the command cannot hold a NUL character".into());
        }
        if !self
            .dir
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(format!(
                "the directory {} must be inside the project: relative, without `..`",
                self.dir.display()
            ));
        }
        if self.limit < Duration::from_secs(1) || self.limit > MAX_CHECK {
            return Err("the check's time limit must be between a second and six hours".into());
        }
        Ok(())
    }

    /// What a run of this command is of: every part of it that changes what is executed or what
    /// it can reach. Each field is named here, so a new one is placed in it or said to be left
    /// out before the build compiles.
    pub fn runs(&self) -> CheckSpec {
        let CheckCommand {
            command,
            dir,
            network,
            // A pass ended within whatever limit it had, and a run stopped at its limit is no
            // pass, so a pass counts under any limit.
            limit: _,
        } = self;
        CheckSpec {
            command: command.clone(),
            dir: dir.clone(),
            network: *network,
        }
    }

    /// Whether `run` was a run of this command, so its result counts for it: the whole of what it
    /// ran is the same.
    pub fn ran(&self, run: &CheckRun) -> bool {
        run.of == self.runs()
    }
}

/// What a check run was of, recorded with it (R7, round 4).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckSpec {
    pub command: String,
    pub dir: PathBuf,
    /// Whether it had the network: a pass with it says nothing about a run without.
    pub network: bool,
}

/// What a merge brings, as one patch: its diff against what it merges into, binary files whole,
/// with each hunk's line numbers and each file's blob names left out and nothing else, hashed. Two
/// candidates of one merge carry the same change when theirs are equal, however far the lines
/// moved; a hunk, a line around one, a file, a mode or a byte of whitespace that differs makes
/// another change (R7, round 3).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeId(pub String);

/// The builder's approval of a held merge, recorded with it: the candidate they were shown, the
/// target it was made on, and the change it carries. Landing is allowed for that candidate, or for
/// one made again on a target that moved since that carries the same change.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Approval {
    pub commit: CommitId,
    pub onto: CommitId,
    pub change: ChangeId,
}

/// An approved merge made again on a target that moved since the review, and what came of
/// comparing its change with the one approved.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Remade {
    pub task: TaskId,
    /// The candidate made again.
    pub commit: CommitId,
    /// How many commits the target's first-parent history gained since the one the builder
    /// reviewed on, when git could count them.
    #[serde(default)]
    pub moved: Option<u32>,
    pub carries: Carries,
}

impl Remade {
    /// What came of it, for the task's thread, the Log and the agents: "made again on main, which
    /// had moved 2 commits since the review: it carries the change approved, so the approval
    /// holds".
    pub fn words(&self, target: &str) -> String {
        let moved = match self.moved {
            Some(1) => " 1 commit".to_owned(),
            Some(n) => format!(" {n} commits"),
            None => String::new(),
        };
        let on = format!("made again on {target}, which had moved{moved} since the review");
        match self.carries {
            Carries::Same => format!("{on}: it carries the change approved, so the approval holds"),
            Carries::Different => format!(
                "{on}: it carries another change than the one approved, so it waits for review \
                 again"
            ),
        }
    }
}

/// Whether a merge made again carries the change the builder approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Carries {
    /// The same change: the approval speaks for the new candidate, which lands once its check,
    /// where one gates it, passes.
    Same,
    /// Another change: the approval is spent, and the merge waits for review again.
    Different,
}

/// One run of the check command on a merge made ready.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckRun {
    pub task: TaskId,
    /// The commit the merge would put on its target, whose files it ran on.
    pub commit: CommitId,
    /// That commit's tree. A pass on the same tree of the same [`CheckSpec`] counts for any merge
    /// that would make that tree, at any level, so it is not run twice.
    pub tree: String,
    #[serde(flatten)]
    pub of: CheckSpec,
    pub outcome: CheckOutcome,
    /// The end of what it printed, standard error and output together, as [`tail`] keeps it.
    pub output: String,
    pub took: Duration,
    /// For a pass taken over without running: the commit whose run passed on the same files.
    pub reused: Option<CommitId>,
    /// The project's file that holds the whole of what it printed, up to [`LOG_BYTES`], since
    /// [`Self::output`] keeps only the end. `None` for a run that could not start, and for every
    /// run stored before R12.
    #[serde(default)]
    pub log: Option<FileId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    /// It exited 0: the merge may go on.
    Passed,
    /// It exited with another code, or was ended by a signal. The work goes back.
    Failed { exit: Option<i32> },
    /// It ran past its limit and was stopped with everything it started. What it printed until
    /// then is kept as any run's is.
    TimedOut,
    /// It never ran its course: the files could not be copied out, no sandbox could be made, or
    /// the shell could not find or run its program (exit 126 or 127).
    CouldNotRun { why: String },
}

impl CheckOutcome {
    pub fn passed(&self) -> bool {
        matches!(self, CheckOutcome::Passed)
    }

    /// Whether the work is at fault, so it goes back to its assignee. A check that timed out or
    /// could not run says nothing about the work: the builder is told, and decides.
    pub fn fails_the_work(&self) -> bool {
        matches!(self, CheckOutcome::Failed { .. })
    }

    /// The outcome in a few words.
    pub fn words(&self) -> String {
        match self {
            CheckOutcome::Passed => "passed".into(),
            CheckOutcome::Failed { exit: Some(code) } => format!("failed, exit {code}"),
            CheckOutcome::Failed { exit: None } => "failed, ended by a signal".into(),
            CheckOutcome::TimedOut => "ran past its time limit and was stopped".into(),
            CheckOutcome::CouldNotRun { why } => format!("could not run: {why}"),
        }
    }
}

/// The most lines of a check's output the log keeps.
pub const OUTPUT_LINES: usize = 200;
/// The most bytes of a check's output the log keeps.
pub const OUTPUT_BYTES: usize = 16 * 1024;
/// The most bytes of a check's output its whole log keeps, from the start: the end is in
/// [`CheckRun::output`] whatever the length.
pub const LOG_BYTES: u64 = 64 * 1024 * 1024;
/// The lines of a failing check's output its assignee is told.
pub const TOLD_LINES: usize = 40;

/// The last `lines` lines of `text`, within `bytes`, with terminal colour codes and every control
/// and format character but the tab removed, so what the builder and the agents read cannot hide
/// or reorder text.
pub fn tail(text: &str, lines: usize, bytes: usize) -> String {
    let clean = strip_escapes(text);
    let kept: Vec<&str> = clean.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut size = 0;
    for line in kept.iter().rev().take(lines) {
        let line: String = line
            .chars()
            .filter(|c| *c == '\t' || (!c.is_control() && !crate::objective::is_format(*c)))
            .collect();
        size += line.len() + 1;
        if size > bytes {
            break;
        }
        out.push(line);
    }
    out.reverse();
    out.join("\n")
}

/// `text` without ANSI escape sequences: CSI (`ESC [ ... final`) and OSC (`ESC ] ... BEL`).
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                for c in chars.by_ref() {
                    if c == '\u{7}' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    // A carriage return redraws a progress line; only what was drawn last is kept.
    out.lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The diff of a merge as the builder reads it: what landing it would change on what it goes
/// into, from the commit it was made on to the commit it would put there. Worked out from the
/// repository on request, so none of it is in the log. Files come in pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeDiff {
    pub task: TaskId,
    /// What it goes into, as it was when the merge was made ready.
    pub base: CommitId,
    /// The commit landing it would put there.
    pub commit: CommitId,
    /// Every file the merge changes, in the order of the pages, each with its counts.
    pub changed: Vec<Changed>,
    /// This page's files with their lines.
    pub files: Vec<FileDiff>,
    /// From 0.
    pub page: usize,
    pub pages: usize,
}

/// A file in the list of what a merge changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub path: String,
    /// The path it had, for a renamed file.
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// Lines added and removed; `None` for a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// The page it is on.
    pub page: usize,
}

/// A task's merge request as its report carries it: the reported commit, what it changes on the
/// commit it shares with main, and the first [`SUMMARY_FILES`] files with their counts. Small on
/// purpose, since every review reads it: the whole diff is `read_merge_request`'s.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangeSummary {
    /// The task's branch, such as `x100/agt_...-tsk_...`.
    pub branch: String,
    /// Where it leaves main: the newest commit both have.
    pub base: CommitId,
    /// The commit the report was made at.
    pub commit: CommitId,
    pub files: Vec<ChangedFile>,
    /// Every file it changes, those not in `files` too.
    pub total_files: u32,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: FileStatus,
    /// `None` for a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

impl ChangeSummary {
    pub fn of(branch: String, base: CommitId, commit: CommitId, changed: &[Changed]) -> Self {
        let count = |n: Option<u32>| n.unwrap_or(0);
        ChangeSummary {
            branch,
            base,
            commit,
            files: changed
                .iter()
                .take(SUMMARY_FILES)
                .map(|c| ChangedFile {
                    path: c.path.clone(),
                    status: c.status,
                    added: c.added,
                    removed: c.removed,
                })
                .collect(),
            total_files: u32::try_from(changed.len()).unwrap_or(u32::MAX),
            added: changed.iter().map(|c| count(c.added)).sum(),
            removed: changed.iter().map(|c| count(c.removed)).sum(),
        }
    }

    /// The files it changes that `files` leaves out, with their lines.
    pub fn left_out(&self) -> (u32, u32, u32) {
        let shown = |f: fn(&ChangedFile) -> Option<u32>| -> u32 {
            self.files.iter().map(|c| f(c).unwrap_or(0)).sum()
        };
        (
            self.total_files
                .saturating_sub(u32::try_from(self.files.len()).unwrap_or(u32::MAX)),
            self.added.saturating_sub(shown(|c| c.added)),
            self.removed.saturating_sub(shown(|c| c.removed)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub body: FileBody,
}

/// What of a file's change is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileBody {
    Hunks(Vec<Hunk>),
    /// A file git reads as binary: named, not shown.
    Binary,
    /// More changed lines than [`FILE_LINES_MAX`]: named with the count, not shown.
    TooLarge {
        lines: u32,
    },
    /// A file a tool writes, such as a lockfile, or one `.gitattributes` marks generated: named
    /// with the count, not shown.
    Generated {
        lines: u32,
    },
    /// A rename or a change of mode alone: no line changed.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    /// What git names the hunk by, such as the function it is in.
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Its number in the file before, for a line kept or removed.
    pub old: Option<u32>,
    /// Its number in the file the merge would make, for a line kept or added.
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

/// A file with more changed lines than this is named with its count, not shown.
pub const FILE_LINES_MAX: u32 = 2_000;
/// About how many changed lines a page of the builder's holds; a file is never split, so a page
/// may hold more.
pub const PAGE_LINES: u32 = 3_000;
/// About how many changed lines a page an agent reads holds: smaller than the builder's, since a
/// page is one tool result in the agent's context.
pub const AGENT_PAGE_LINES: u32 = 600;
/// The most files a report's [`ChangeSummary`] names; the rest are counted.
pub(crate) const SUMMARY_FILES: usize = 12;

/// Whether `path` is a file a tool writes rather than a person, by its name: lockfiles and
/// minified bundles. A file `.gitattributes` marks `linguist-generated` or `-diff` is generated
/// too; that is read from the repository.
pub fn generated(path: &str) -> bool {
    let name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    const NAMES: &[&str] = &[
        "Cargo.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lockb",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "go.sum",
        "composer.lock",
        "Gemfile.lock",
        "flake.lock",
    ];
    NAMES.contains(&name) || name.ends_with(".min.js") || name.ends_with(".min.css")
}

/// The pages `changed` files fall on, in order: files are added to a page until it holds
/// `per_page` changed lines, and a file counts no more than [`FILE_LINES_MAX`] since a larger
/// one is not shown. Returns each file's page and how many pages there are.
pub fn paginate(lines: &[u32], per_page: u32) -> (Vec<usize>, usize) {
    let mut pages = Vec::with_capacity(lines.len());
    let (mut page, mut on_page) = (0usize, 0u32);
    for n in lines {
        let n = (*n).min(FILE_LINES_MAX);
        if on_page > 0 && on_page + n > per_page {
            page += 1;
            on_page = 0;
        }
        on_page += n.max(1);
        pages.push(page);
    }
    let count = if lines.is_empty() { 0 } else { page + 1 };
    (pages, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_review_follows_the_level_and_a_choice_overrides_every_level() {
        use AskMeAbout as L;
        let levels = [
            (L::Nothing, false),
            (L::HighRiskOnly, false),
            (L::MediumAndUp, true),
            (L::EveryDecision, true),
        ];
        for (level, held) in levels {
            let unset = Review::default();
            assert_eq!(unset.holds(level), held, "unset at {level:?}");
            for choice in [false, true] {
                let set = Review {
                    merges: Some(choice),
                    check: None,
                };
                assert_eq!(set.holds(level), choice, "{choice} at {level:?}");
            }
        }
    }

    #[test]
    fn review_reads_back_as_unset_off_or_on() {
        for (stored, read) in [
            (r#"{"merges":null,"check":null}"#, None),
            (r#"{"merges":false,"check":null}"#, Some(false)),
            (r#"{"merges":true,"check":null}"#, Some(true)),
        ] {
            let review: Review = serde_json::from_str(stored).unwrap();
            assert_eq!(review.merges, read, "{stored}");
            assert_eq!(serde_json::to_string(&review).unwrap(), stored);
        }
    }

    #[test]
    fn a_tail_keeps_the_last_lines_without_escapes_or_hidden_characters() {
        let text = "one\ntwo\n\u{1b}[31mred\u{1b}[0m\nfoo\u{202e}bar\nhalf\rdone\n";
        assert_eq!(tail(text, 3, 1000), "red\nfoobar\ndone");
        assert_eq!(tail(text, 10, 12), "foobar\ndone");
        assert_eq!(tail(text, 10, 11), "done");
    }

    #[test]
    fn a_page_holds_whole_files() {
        let (pages, count) = paginate(&[2_500, 400, 100, 9_000, 1, 2_000], PAGE_LINES);
        assert_eq!(pages, vec![0, 0, 0, 1, 1, 2]);
        assert_eq!(count, 3);
        assert_eq!(paginate(&[], PAGE_LINES), (vec![], 0));
    }

    #[test]
    fn a_check_command_is_refused_outside_its_bounds() {
        let ok = CheckCommand {
            command: "cargo test".into(),
            dir: PathBuf::new(),
            limit: DEFAULT_CHECK_LIMIT,
            network: false,
        };
        assert!(ok.check().is_ok());
        for (bad, words) in [
            (
                CheckCommand {
                    command: " ".into(),
                    ..ok.clone()
                },
                "needs a command",
            ),
            (
                CheckCommand {
                    dir: "../up".into(),
                    ..ok.clone()
                },
                "inside the project",
            ),
            (
                CheckCommand {
                    limit: MAX_CHECK + Duration::from_secs(1),
                    ..ok.clone()
                },
                "time limit",
            ),
        ] {
            assert!(bad.check().unwrap_err().contains(words), "{bad:?}");
        }
    }

    #[test]
    fn a_run_counts_for_a_command_only_with_its_command_directory_and_network() {
        let command = CheckCommand {
            command: "cargo test".into(),
            dir: PathBuf::new(),
            limit: DEFAULT_CHECK_LIMIT,
            network: false,
        };
        let run: CheckRun = serde_json::from_value(serde_json::json!({
            "task": "tsk_01M7S1XYM6VCEMPC5H82JY52SF",
            "commit": "aca70d34e109464feb6b10445ff623ad0423679f",
            "tree": "987bd01c88a3ebce97f764df785bb1f79d9cbe59",
            "command": "cargo test",
            "dir": "",
            "network": false,
            "outcome": "passed",
            "output": "",
            "took": {"secs": 3, "nanos": 0},
            "reused": null
        }))
        .unwrap();
        assert!(command.ran(&run));
        for other in [
            CheckCommand {
                network: true,
                ..command.clone()
            },
            CheckCommand {
                dir: "web".into(),
                ..command.clone()
            },
            CheckCommand {
                command: "cargo test --all".into(),
                ..command.clone()
            },
        ] {
            assert!(!other.ran(&run), "{other:?}");
        }
        let longer = CheckCommand {
            limit: MAX_CHECK,
            ..command.clone()
        };
        assert!(longer.ran(&run), "{longer:?}");
    }
}
