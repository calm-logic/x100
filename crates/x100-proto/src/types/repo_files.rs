use serde::{Deserialize, Serialize};
use x100_core::bytes::Bytes;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, ProjectId};
use x100_core::repo_file::FileKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum FileFrom {
    Main,
    Worktree { agent: AgentId },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadPath {
    pub project: ProjectId,
    pub path: String,
    pub from: FileFrom,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum ReadFrom {
    Main { commit: CommitId },
    Worktree { agent: AgentId },
}

impl ReadFrom {
    pub fn place(&self) -> FileFrom {
        match self {
            ReadFrom::Main { .. } => FileFrom::Main,
            ReadFrom::Worktree { agent } => FileFrom::Worktree { agent: *agent },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathContent {
    pub path: String,
    pub absolute: String,
    pub read_from: ReadFrom,
    pub size: u64,
    pub kind: FileKind,
    pub media_type: String,
    pub offset: u64,
    pub data: Bytes,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindPaths {
    pub project: ProjectId,
    pub from: FileFrom,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FoundPath {
    pub path: String,
    pub from: FileFrom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundPaths {
    pub found: Vec<Option<FoundPath>>,
}
