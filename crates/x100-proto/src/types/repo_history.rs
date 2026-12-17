use serde::{Deserialize, Serialize};
use x100_core::git::{CommitId, CommitSummary};
use x100_core::id::ProjectId;
use x100_core::review::{Changed, FileDiff};

use super::{FileFrom, ReadFrom};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListFolder {
    pub project: ProjectId,
    pub path: String,
    pub from: FileFrom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    pub read_from: ReadFrom,
    pub entries: Vec<FolderEntry>,
    pub withheld: u32,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File,
    Link,
    Submodule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadHistory {
    pub project: ProjectId,
    pub head: Option<CommitId>,
    pub skip: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub head: CommitId,
    pub skip: u32,
    pub commits: Vec<CommitSummary>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadCommit {
    pub project: ProjectId,
    pub commit: CommitId,
    pub page: usize,
}

pub const COMMIT_NAMES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindCommits {
    pub project: ProjectId,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundCommits {
    pub found: Vec<Option<CommitId>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDiff {
    pub commit: CommitSummary,
    pub message: String,
    pub base: Option<CommitId>,
    pub changed: Vec<Changed>,
    pub files: Vec<FileDiff>,
    pub total: ChangeTotal,
    pub page: usize,
    pub pages: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTotal {
    pub files: usize,
    pub added: u64,
    pub removed: u64,
}
