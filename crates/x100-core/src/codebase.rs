use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::git::CommitId;
use crate::id::{AgentId, BranchId, CodebaseId, RunId, TaskId};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Codebase {
    pub id: CodebaseId,
    pub name: String,
    pub path: PathBuf,
    #[serde(default = "default_branch_name")]
    pub default_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

fn default_branch_name() -> String {
    "main".to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchStatus {
    Active,
    Merged,
    Discarded,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Branch {
    pub id: BranchId,
    pub codebase: CodebaseId,
    pub run: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    pub worker: AgentId,
    pub name: String,
    pub base: CommitId,
    pub head: CommitId,
    pub status: BranchStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CommitRecord {
    pub hash: CommitId,
    pub codebase: CodebaseId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    pub worker: AgentId,
    pub message: String,
    pub at: Timestamp,
}
