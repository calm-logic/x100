//! Worktrees and merges.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};

use super::{Git, name_ok, out, run, run_raw};
use crate::error::{Error, Result, io};

/// One commit of a worktree at a time in this daemon. A report and a handoff can commit the
/// same worktree in the same second; each stages what is there and, finding it changed,
/// commits, so the second found nothing left to commit, and git said so only on its standard
/// output, which no error carried (log #24730). Now the second waits and finds the tree clean.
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

/// How a merge ended. A conflict is a result, not an error: the merge is undone and the caller
/// decides what to do, which for a task is to send it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeOutcome {
    /// The target already had everything.
    UpToDate,
    /// The target branch now points at `commit`, a merge or a fast-forward.
    Merged { commit: CommitId },
    /// Nothing changed. `files` conflict and `detail` is git's account.
    Conflict { files: Vec<String>, detail: String },
}

impl Git {
    /// Creates the agent's worktree ([`Git::worktree_path`]) on `branch`: a new branch starting
    /// at `from`, or the branch as it is when it is there already, for a worktree made again.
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

    /// Removes an agent's worktree, with whatever is uncommitted in it. The branch stays.
    pub fn remove_worktree(&self, agent: AgentId) -> Result<()> {
        self.forget_private(&self.worktree_path(agent));
        self.remove_worktree_now(agent)
    }

    fn remove_worktree_now(&self, agent: AgentId) -> Result<()> {
        let path = self.worktree_path(agent);
        let p = path.to_string_lossy();
        run(&self.project, ["worktree", "remove", "--force", &p], &[]).map(drop)
    }

    /// Creates the agent's worktree for `task` ([`Git::task_worktree_path`]) on `branch`: a new
    /// branch starting at `from`, or the branch as it is when it is there already, for a
    /// worktree made again.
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

    /// Removes an agent's worktree for a task, with whatever is uncommitted in it. The branch stays.
    pub fn remove_task_worktree(&self, agent: AgentId, task: TaskId) -> Result<()> {
        self.forget_private(&self.task_worktree_path(agent, task));
        self.remove_task_worktree_now(agent, task)
    }

    fn remove_task_worktree_now(&self, agent: AgentId, task: TaskId) -> Result<()> {
        let path = self.task_worktree_path(agent, task);
        let p = path.to_string_lossy();
        run(&self.project, ["worktree", "remove", "--force", &p], &[]).map(drop)
    }

    /// Moves the files git ignores in an agent's worktree, its build output above all, into
    /// `trash` beside it, and returns what it moved. A rename on the same disk, so it is quick
    /// and a build started next finds nothing half removed; the caller removes `trash` after.
    /// Nothing tracked or merely untracked is touched.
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

    /// Commits everything in `worktree` (staged, unstaged and untracked changes, deletions,
    /// modes) to the branch it has checked out, so a merge of that branch carries it. Returns the
    /// new commit, or `None` when there was nothing to commit. Ignored files are left out, as git
    /// leaves them out, and so is what [`super::LEFT_OUT`] names, ignored or not.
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
            // The agent's own git, in its sandbox, may have committed what was staged since.
            let left = run_raw(worktree, ["diff", "--cached", "--quiet"], &[])?;
            return match left.status.code() {
                Some(0) => Ok(None),
                _ => Err(e),
            };
        }
        out(worktree, ["rev-parse", "HEAD"], &[]).map(|c| Some(CommitId(c)))
    }

    /// Points the ref `name` at `commit`, making it if it is missing.
    pub fn set_ref(&self, name: &str, commit: &CommitId) -> Result<()> {
        self.synced(|_| self.set_ref_now(name, commit))
    }

    fn set_ref_now(&self, name: &str, commit: &CommitId) -> Result<()> {
        name_ok(name)?;
        name_ok(&commit.0)?;
        run(&self.project, ["update-ref", name, &commit.0], &[]).map(drop)
    }

    /// Deletes the ref `name` if it exists.
    pub fn delete_ref(&self, name: &str) -> Result<()> {
        self.synced(|_| self.delete_ref_now(name))
    }

    fn delete_ref_now(&self, name: &str) -> Result<()> {
        name_ok(name)?;
        run(&self.project, ["update-ref", "-d", name], &[]).map(drop)
    }

    /// Merges branch `from` into whatever branch `into` (a worktree, or the project directory) has
    /// checked out. A merge needs a checked-out target, and x100 keeps every branch in one.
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
            // Refused before it began, for instance over uncommitted changes the merge would
            // overwrite. Nothing to undo.
            return Err(Error::Git {
                args: format!("merge {from}"),
                said: format!("{detail}\n{}", super::said(&merge)),
            });
        }
        run(into, ["merge", "--abort"], &[])?;
        Ok(MergeOutcome::Conflict { files, detail })
    }
}
