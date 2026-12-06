use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};

use super::{Git, name_ok, out, run, run_raw};
use crate::error::{Error, Result, io};

fn commit_lock(worktree: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let key = worktree
        .canonicalize()
        .unwrap_or_else(|_| worktree.to_path_buf());
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Arc::clone(locks.entry(key).or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeOutcome {
    UpToDate,
    Merged { commit: CommitId },
    Conflict { files: Vec<String>, detail: String },
}

impl Git {
    pub fn create_worktree(&self, agent: AgentId, branch: &str, from: &str) -> Result<PathBuf> {
        name_ok(branch)?;
        name_ok(from)?;
        let path = self.worktree_path(agent);
        if path.exists() {
            return Err(Error::WorktreeExists(path));
        }
        let parent = path.parent().expect("a worktree path has a parent");
        std::fs::create_dir_all(parent).map_err(io(parent))?;
        self.add_worktree(&path, branch, from)?;
        Ok(path)
    }

    fn add_worktree(&self, path: &Path, branch: &str, from: &str) -> Result<()> {
        let p = path.to_string_lossy();
        let exists = self.resolve_now(&format!("refs/heads/{branch}")).is_ok();
        let args: Vec<&str> = if exists {
            vec!["worktree", "add", "-q", &p, branch]
        } else {
            vec!["worktree", "add", "-q", "-b", branch, &p, from]
        };
        run(&self.project, args, &[]).map(drop)
    }

    pub fn remove_worktree(&self, agent: AgentId) -> Result<()> {
        self.forget_private(&self.worktree_path(agent));
        self.remove_worktree_now(agent)
    }

    fn remove_worktree_now(&self, agent: AgentId) -> Result<()> {
        let path = self.worktree_path(agent);
        let p = path.to_string_lossy();
        run(&self.project, ["worktree", "remove", "--force", &p], &[]).map(drop)
    }

    pub fn create_task_worktree(
        &self,
        agent: AgentId,
        task: TaskId,
        branch: &str,
        from: &str,
    ) -> Result<PathBuf> {
        name_ok(branch)?;
        name_ok(from)?;
        let path = self.task_worktree_path(agent, task);
        if path.exists() {
            return Err(Error::WorktreeExists(path));
        }
        let parent = path.parent().expect("a worktree path has a parent");
        std::fs::create_dir_all(parent).map_err(io(parent))?;
        self.add_worktree(&path, branch, from)?;
        Ok(path)
    }

    pub fn remove_task_worktree(&self, agent: AgentId, task: TaskId) -> Result<()> {
        self.forget_private(&self.task_worktree_path(agent, task));
        self.remove_task_worktree_now(agent, task)
    }

    fn remove_task_worktree_now(&self, agent: AgentId, task: TaskId) -> Result<()> {
        let path = self.task_worktree_path(agent, task);
        let p = path.to_string_lossy();
        run(&self.project, ["worktree", "remove", "--force", &p], &[]).map(drop)
    }

    pub fn move_ignored(&self, worktree: &Path, trash: &Path) -> Result<Vec<String>> {
        let listed = run(
            worktree,
            [
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
            &[],
        )?;
        let names: Vec<String> = listed
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).trim_end_matches('/').to_owned())
            .collect();
        if names.is_empty() {
            return Ok(names);
        }
        std::fs::create_dir_all(trash).map_err(io(trash))?;
        for (n, name) in names.iter().enumerate() {
            let from = worktree.join(name);
            let to = trash.join(n.to_string());
            std::fs::rename(&from, &to).map_err(io(&from))?;
        }
        Ok(names)
    }

    pub fn commit(&self, worktree: &Path, message: &str) -> Result<Option<CommitId>> {
        let lock = commit_lock(worktree);
        let _one_at_a_time = lock.lock().unwrap_or_else(|e| e.into_inner());
        self.synced(|seen| {
            self.refused(worktree, seen)?;
            self.require_resolved_head(worktree)?;
            self.head_is_own(worktree)?;
            self.take_index(worktree)?;
            self.commit_now(worktree, message)
        })
    }

    fn commit_now(&self, worktree: &Path, message: &str) -> Result<Option<CommitId>> {
        super::add_all(worktree, &[])?;
        let staged = run_raw(worktree, ["diff", "--cached", "--quiet"], &[])?;
        match staged.status.code() {
            Some(0) => return Ok(None),
            Some(1) => {}
            _ => {
                return Err(Error::Git {
                    args: "diff --cached --quiet".into(),
                    said: super::said(&staged),
                });
            }
        }
        if let Err(e) = run(worktree, ["commit", "-q", "-m", message], &[]) {
            let left = run_raw(worktree, ["diff", "--cached", "--quiet"], &[])?;
            return match left.status.code() {
                Some(0) => Ok(None),
                _ => Err(e),
            };
        }
        out(worktree, ["rev-parse", "HEAD"], &[]).map(|c| Some(CommitId(c)))
    }

    pub fn merge(&self, into: &Path, from: &str) -> Result<MergeOutcome> {
        self.synced(|_| {
            self.head_is_own(into)?;
            self.merge_now(into, from)
        })
    }

    fn merge_now(&self, into: &Path, from: &str) -> Result<MergeOutcome> {
        name_ok(from)?;
        let before = out(into, ["rev-parse", "HEAD"], &[])?;
        let message = format!("x100: merge {from}");
        let merge = run_raw(into, ["merge", "--no-edit", "-m", &message, from], &[])?;
        if merge.status.success() {
            let after = out(into, ["rev-parse", "HEAD"], &[])?;
            return Ok(if after == before {
                MergeOutcome::UpToDate
            } else {
                MergeOutcome::Merged {
                    commit: CommitId(after),
                }
            });
        }
        let unmerged = run(into, ["diff", "--name-only", "--diff-filter=U", "-z"], &[])?;
        let files: Vec<String> = unmerged
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        let detail = String::from_utf8_lossy(&merge.stdout).trim().to_owned();
        if files.is_empty() {
            return Err(Error::Git {
                args: format!("merge {from}"),
                said: format!("{detail}\n{}", super::said(&merge)),
            });
        }
        run(into, ["merge", "--abort"], &[])?;
        Ok(MergeOutcome::Conflict { files, detail })
    }
}
