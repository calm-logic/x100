//! Threads: what is said about a task at any level of the tree, or about a file. A comment, from
//! the builder or an agent, goes to the agent that owns what it is on, which acts on it and may
//! answer in the same thread. A task's thread also holds, in the order the log made them, the
//! recordings agents made of its work and the reports on it, so its comments and its evidence
//! read as one history.

use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::git::CommitId;
use crate::id::{AgentId, CommentId, FileId, TaskId};
use crate::party::Party;
use crate::review::{CheckRun, Remade};
use crate::task::Report;
use crate::time::Timestamp;

/// What a comment is on. Written as the task's or the file's own id, whose prefix says which, so
/// a model names a target the way it names everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Task(TaskId),
    File(FileId),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Task(t) => t.fmt(f),
            Target::File(x) => x.fmt(f),
        }
    }
}

impl std::str::FromStr for Target {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        if let Ok(t) = s.parse::<TaskId>() {
            return Ok(Target::Task(t));
        }
        s.parse::<FileId>()
            .map(Target::File)
            .map_err(|_| format!("`{s}` is neither a task's id nor a file's"))
    }
}

impl Serialize for Target {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Target {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Comment {
    pub id: CommentId,
    pub on: Target,
    pub by: Party,
    pub body: String,
    /// The comment in the same thread it answers.
    #[serde(default)]
    pub in_reply_to: Option<CommentId>,
    /// The line of a merge's diff it is on, for a comment on a task whose merge the builder is
    /// reviewing. A comment stored before R7 is on no line. Boxed, so a comment on no line, the
    /// most of them, stays small.
    #[serde(default)]
    pub at: Option<Box<Line>>,
}

/// The line the builder points at in a merge's diff, as a client sends it: the daemon reads the
/// rest of [`Line`] from the repository.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineRef {
    /// The file as `commit` has it, or for a removed line, as the target had it.
    pub file: String,
    /// From 1, in the file as `commit` has it, or for a removed line, as the target had it.
    pub line: u32,
    /// The commit the diff showed: the merge made ready.
    pub commit: CommitId,
    /// A line the merge removes, numbered in the file before it.
    #[serde(default)]
    pub removed: bool,
}

/// Where a comment on a merge's diff is: a line of a file as the merge would leave it, or one it
/// removes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Line {
    pub file: String,
    /// From 1, in the file as `commit` has it; for a removed line, in the file before the merge.
    pub line: u32,
    /// The commit the line was read at: the one the merge would land.
    pub commit: CommitId,
    /// For a line the merge removes, the commit under it that removed it, by whose task the
    /// comment was routed. A comment stored before removed lines could be commented on is on a
    /// line the merge leaves.
    #[serde(default)]
    pub removed: Option<CommitId>,
    /// The line as it read, so the comment still says what it was about once the line has moved
    /// or gone.
    pub text: String,
    /// The lines around it as they read, each with its number, the commented one marked `>`.
    pub around: String,
    /// Who the branches' history says wrote the line, or removed it, which the comment went to.
    /// `None` when the line was on the target before the work, and it went to the task's owner.
    pub writer: Option<Wrote>,
}

/// The agent that wrote a line, and the task it wrote it in: the lowest task under the merged one
/// whose merge brought the line's commit. Where the history cannot go lower (a merge an earlier
/// build made by a fast-forward), the lowest it reached, whose assignee passes the comment on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Wrote {
    pub agent: AgentId,
    pub task: TaskId,
}

/// One entry of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadEntry {
    pub seq: Seq,
    pub at: Timestamp,
    pub said: Said,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    Comment(Comment),
    /// A recording of the task's work. The file is the record; this places it in the thread.
    Evidence {
        file: FileId,
        by: Party,
    },
    /// A report on the task, which carries the recordings of the work under it.
    Report {
        by: AgentId,
        report: Report,
    },
    /// A run of the project's check command on the task's merge.
    Check(CheckRun),
    /// The task's approved merge was made again on a target that moved since the review.
    Remade(Remade),
}

impl ThreadEntry {
    pub fn comment(&self) -> Option<&Comment> {
        match &self.said {
            Said::Comment(c) => Some(c),
            _ => None,
        }
    }
}

/// Whether `comment` in `thread` has an answer: a later comment in reply to it by someone other
/// than its author.
pub fn answered(thread: &[ThreadEntry], comment: CommentId) -> bool {
    let Some(asked) = thread
        .iter()
        .filter_map(ThreadEntry::comment)
        .find(|c| c.id == comment)
    else {
        return false;
    };
    thread
        .iter()
        .filter_map(ThreadEntry::comment)
        .any(|c| c.in_reply_to == Some(comment) && c.by != asked.by)
}
