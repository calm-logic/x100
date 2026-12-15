use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::git::CommitId;
use crate::id::{AgentId, CommentId, EvidenceId, FileId, TaskId};
use crate::party::Party;
use crate::review::{CheckRun, Remade};
use crate::task::Report;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
        if let Ok(f) = s.parse::<FileId>() {
            return Ok(Target::File(f));
        }
        Err(format!(
            "`{s}` is neither a task id (`tsk_...`) nor a file id (`fil_...`)"
        ))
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
    #[serde(default)]
    pub in_reply_to: Option<CommentId>,
    #[serde(default)]
    pub at: Option<Box<Line>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<FileId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<AgentId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineRef {
    pub file: String,
    pub line: u32,
    pub commit: CommitId,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Line {
    pub file: String,
    pub line: u32,
    pub commit: CommitId,
    #[serde(default)]
    pub removed: Option<CommitId>,
    pub text: String,
    pub around: String,
    pub writer: Option<Wrote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Wrote {
    pub agent: AgentId,
    pub task: TaskId,
}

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
    Evidence { file: FileId, by: Party },
    EvidenceItem { evidence: EvidenceId, by: Party },
    Report { by: AgentId, report: Report },
    Check(CheckRun),
    Remade(Remade),
    Size(crate::size::SizeChange),
}

impl ThreadEntry {
    pub fn comment(&self) -> Option<&Comment> {
        match &self.said {
            Said::Comment(c) => Some(c),
            _ => None,
        }
    }
}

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
