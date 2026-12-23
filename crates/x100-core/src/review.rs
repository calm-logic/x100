use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::AskMeAbout;
use crate::git::CommitId;
use crate::id::{FileId, RunId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Review {
    #[serde(default)]
    pub merges: Option<bool>,
    #[serde(default)]
    pub check: Option<CheckCommand>,
    #[serde(default, skip_serializing_if = "AgentsReview::is_every_part")]
    pub agents: AgentsReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentsReview {
    #[default]
    EveryPart,
    FinishedWork,
}

impl AgentsReview {
    pub const ALL: [AgentsReview; 2] = [AgentsReview::EveryPart, AgentsReview::FinishedWork];

    fn is_every_part(&self) -> bool {
        *self == AgentsReview::EveryPart
    }

    pub(crate) fn parts_of_a_whole(self) -> usize {
        match self {
            AgentsReview::EveryPart => 2,
            AgentsReview::FinishedWork => 1,
        }
    }

    pub(crate) fn final_reviews(self) -> usize {
        match self {
            AgentsReview::EveryPart => 2,
            AgentsReview::FinishedWork => 1,
        }
    }
}

impl Review {
    pub fn holds(&self, level: AskMeAbout) -> bool {
        self.merges.unwrap_or(match level {
            AskMeAbout::Nothing | AskMeAbout::HighRiskOnly => false,
            AskMeAbout::MediumAndUp | AskMeAbout::EveryDecision => true,
        })
    }
}

pub(crate) const MAX_CHECK: Duration = Duration::from_secs(6 * 3600);
pub const DEFAULT_CHECK_LIMIT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckCommand {
    pub command: String,
    #[serde(default)]
    pub dir: PathBuf,
    pub limit: Duration,
    #[serde(default)]
    pub network: bool,
}

impl CheckCommand {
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

    pub fn runs(&self) -> CheckSpec {
        let CheckCommand {
            command,
            dir,
            network,
            limit: _,
        } = self;
        CheckSpec {
            command: command.clone(),
            dir: dir.clone(),
            network: *network,
        }
    }

    pub fn ran(&self, run: &CheckRun) -> bool {
        run.of == self.runs()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckSpec {
    pub command: String,
    pub dir: PathBuf,
    pub network: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Approval {
    pub commit: CommitId,
    pub onto: CommitId,
    pub change: ChangeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MergeKey {
    pub run: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

impl std::fmt::Display for MergeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.task {
            Some(task) => write!(f, "{task}"),
            None => write!(f, "{}", self.run),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Remade {
    pub run: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    pub commit: CommitId,
    #[serde(default)]
    pub moved: Option<u32>,
    pub carries: Carries,
}

impl Remade {
    pub fn key(&self) -> MergeKey {
        MergeKey {
            run: self.run,
            task: self.task,
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Carries {
    Same,
    Different,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CheckRun {
    pub run: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    pub commit: CommitId,
    pub tree: String,
    #[serde(flatten)]
    pub of: CheckSpec,
    pub outcome: CheckOutcome,
    pub output: String,
    pub took: Duration,
    pub reused: Option<CommitId>,
    #[serde(default)]
    pub log: Option<FileId>,
}

impl CheckRun {
    pub fn key(&self) -> MergeKey {
        MergeKey {
            run: self.run,
            task: self.task,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Passed,
    Failed { exit: Option<i32> },
    TimedOut,
    CouldNotRun { why: String },
}

impl CheckOutcome {
    pub fn passed(&self) -> bool {
        matches!(self, CheckOutcome::Passed)
    }

    pub fn fails_the_work(&self) -> bool {
        matches!(self, CheckOutcome::Failed { .. })
    }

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

pub const OUTPUT_LINES: usize = 200;
pub const OUTPUT_BYTES: usize = 16 * 1024;
pub const LOG_BYTES: u64 = 64 * 1024 * 1024;
pub const TOLD_LINES: usize = 40;

pub fn tail(text: &str, lines: usize, bytes: usize) -> String {
    let clean = strip_escapes(text);
    let kept: Vec<&str> = clean.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut size = 0;
    for line in kept.iter().rev().take(lines) {
        let line: String = line
            .chars()
            .filter(|c| *c == '\t' || (!c.is_control() && !is_format(*c)))
            .collect();
        size += line.len() + 1;
        if size > bytes {
            if out.is_empty() {
                let from = line.len().saturating_sub(bytes);
                out.push(line[line.ceil_char_boundary(from)..].to_owned());
            }
            break;
        }
        out.push(line);
    }
    out.reverse();
    out.join("\n")
}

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
    out.lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeDiff {
    pub task: TaskId,
    pub base: CommitId,
    pub commit: CommitId,
    pub changed: Vec<Changed>,
    pub files: Vec<FileDiff>,
    pub page: usize,
    pub pages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub page: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangeSummary {
    pub branch: String,
    pub base: CommitId,
    pub commit: CommitId,
    pub files: Vec<ChangedFile>,
    pub total_files: u32,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: FileStatus,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileBody {
    Hunks(Vec<Hunk>),
    Binary,
    TooLarge { lines: u32 },
    Generated { lines: u32 },
    Credentials,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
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

pub const FILE_LINES_MAX: u32 = 2_000;
pub const PAGE_LINES: u32 = 3_000;
pub const AGENT_PAGE_LINES: u32 = 600;
pub(crate) const SUMMARY_FILES: usize = 12;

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

pub fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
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
                    agents: AgentsReview::default(),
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
            assert_eq!(review.agents, AgentsReview::EveryPart, "{stored}");
            assert_eq!(serde_json::to_string(&review).unwrap(), stored);
        }
    }

    #[test]
    fn a_tail_keeps_the_last_lines_without_escapes_or_hidden_characters() {
        let text = "one\ntwo\n\u{1b}[31mred\u{1b}[0m\nfoo\u{202e}bar\nhalf\rdone\n";
        assert_eq!(tail(text, 3, 1000), "red\nfoobar\ndone");
        assert_eq!(tail(text, 10, 12), "foobar\ndone");
        assert_eq!(tail(text, 10, 11), "done");
        assert_eq!(tail("one long l\u{ed}ne", 10, 3), "ne");
        assert_eq!(tail("one long l\u{ed}ne", 10, 4), "\u{ed}ne");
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
            "run": "run_01M7S1XYM6VCEMPC5H82JY52SF",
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
