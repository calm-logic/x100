//! Threads: what is said about a task at any level of the tree, or about a file. A comment, from
//! the builder or an agent, goes to the agent that owns what it is on, which acts on it and may
//! answer in the same thread. A task's thread also holds, in the order the log made them, the
//! recordings agents made of its work and the reports on it, so its comments and its evidence
//! read as one history.

use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::id::{AgentId, CommentId, FileId, TaskId};
use crate::party::Party;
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
