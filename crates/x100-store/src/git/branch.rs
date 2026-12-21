use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, RunId};

use super::stage::IndexLock;
use super::{Git, name_ok, out, run, run_raw, unmerged};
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

    pub fn create_run_worktree(
        &self,
        agent: AgentId,
        of: RunId,
        branch: &str,
        from: &str,
    ) -> Result<PathBuf> {
        name_ok(branch)?;
        name_ok(from)?;
        let path = self.run_worktree_path(agent, of);
        if path.exists() {
            return Err(Error::WorktreeExists(path));
        }
        let parent = path.parent().expect("a worktree path has a parent");
        std::fs::create_dir_all(parent).map_err(io(parent))?;
        self.add_worktree(&path, branch, from)?;
        Ok(path)
    }

    pub fn remove_run_worktree(&self, agent: AgentId, of: RunId) -> Result<()> {
        self.forget_private(&self.run_worktree_path(agent, of));
        self.remove_run_worktree_now(agent, of)
    }

    fn remove_run_worktree_now(&self, agent: AgentId, of: RunId) -> Result<()> {
        let path = self.run_worktree_path(agent, of);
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
        let target = self.target_ref(worktree)?;
        refuse_unfinished_merge(worktree)?;
        let lock = IndexLock::take(worktree)?;
        let index = self.stage(worktree)?;
        let parent = self.tip_of(&target)?;
        let tree = out(&self.project, ["write-tree"], &index.env())?;
        if out(
            &self.project,
            ["rev-parse", &format!("{parent}^{{tree}}")],
            &[],
        )? == tree
        {
            return Ok(None);
        }
        let commit = out(
            &self.project,
            ["commit-tree", &tree, "-p", &parent, "-m", message],
            &[],
        )?;
        let reflog = format!("commit: {message}");
        run(
            &self.project,
            ["update-ref", "-m", &reflog, &target, &commit, &parent],
            &[],
        )?;
        lock.replace_with(&index)?;
        Ok(Some(CommitId(commit)))
    }

    fn target_ref(&self, worktree: &Path) -> Result<String> {
        if let Some(branch) = self.own_branch(worktree) {
            return Ok(format!("refs/heads/{branch}"));
        }
        let head = run_raw(worktree, ["symbolic-ref", "-q", "HEAD"], &[])?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        if head.is_empty() {
            return Err(Error::Git {
                args: "symbolic-ref HEAD".into(),
                said: format!("{} has no branch checked out", worktree.display()),
            });
        }
        Ok(head)
    }

    fn tip_of(&self, target: &str) -> Result<String> {
        out(
            &self.project,
            ["rev-parse", "--verify", &format!("{target}^{{commit}}")],
            &[],
        )
    }

    pub fn merge(&self, into: &Path, from: &str) -> Result<MergeOutcome> {
        self.synced(|_| {
            self.head_is_own(into)?;
            self.nothing_in_progress(into)?;
            self.merge_now(into, from)
        })
    }

    fn merge_now(&self, into: &Path, from: &str) -> Result<MergeOutcome> {
        name_ok(from)?;
        let target = self.target_ref(into)?;
        let before = self.tip_of(&target)?;
        let lock = IndexLock::take(into)?;
        let own = self.own_git_dir(into, &target)?;
        let env = own.env(into);
        let message = format!("x100: merge {from}");
        let merge = run_raw(into, ["merge", "--no-edit", "-m", &message, from], &env)?;
        if merge.status.success() {
            let after = self.tip_of(&target)?;
            if after == before {
                return Ok(MergeOutcome::UpToDate);
            }
            lock.replace_with(own.index())?;
            return Ok(MergeOutcome::Merged {
                commit: CommitId(after),
            });
        }
        let files = unmerged(into, &env)?;
        let detail = String::from_utf8_lossy(&merge.stdout).trim().to_owned();
        if files.is_empty() {
            return Err(Error::Git {
                args: format!("merge {from}"),
                said: format!("{detail}\n{}", super::said(&merge)),
            });
        }
        run(into, ["merge", "--abort"], &env)?;
        Ok(MergeOutcome::Conflict { files, detail })
    }
}

fn refuse_unfinished_merge(worktree: &Path) -> Result<()> {
    let merging = out(
        worktree,
        [
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "MERGE_HEAD",
        ],
        &[],
    )?;
    if std::fs::symlink_metadata(&merging).is_err() {
        return Ok(());
    }
    Err(Error::Git {
        args: "commit".into(),
        said: format!(
            "{} has a merge in progress. Finish it with `git commit`, or drop it with \
             `git merge --abort`, then try again.",
            worktree.display()
        ),
    })
}
