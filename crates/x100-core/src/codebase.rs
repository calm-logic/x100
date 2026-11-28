//! Codebases, per-task branches, and commits.
//!
//! A project may hold zero or more codebases (most projects have one, backed by the project's
//! primary code directory). Each task may touch zero or more codebases, getting its own branch
//! per `(Task, Codebase)` so parallel tasks (including swarm copies of a single worker) never
//! collide on the same working tree or branch.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::git::CommitId;
use crate::id::{AgentId, BranchId, CodebaseId, TaskId};
use crate::time::Timestamp;

/// A git repository belonging to a project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Codebase {
    pub id: CodebaseId,
    /// Human name, such as "app", "backend", or the folder's name.
    pub name: String,
    pub path: PathBuf,
    /// Main/default branch that accepted top-level work merges into.
    #[serde(default = "default_branch_name")]
    pub default_branch: String,
    /// Hosted repository slug (`owner/name`), if linked or published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

fn default_branch_name() -> String {
    "main".to_owned()
}

/// Lifecycle status of a task branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchStatus {
    Active,
    Merged,
    Discarded,
}

/// A git branch created for one task in one codebase.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Branch {
    pub id: BranchId,
    pub codebase: CodebaseId,
    pub task: TaskId,
    pub worker: AgentId,
    /// Git branch name, such as `x100/tsk_...`.
    pub name: String,
    pub base: CommitId,
    pub head: CommitId,
    pub status: BranchStatus,
}

/// A git commit recorded by a worker on a task's branch in a codebase.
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
