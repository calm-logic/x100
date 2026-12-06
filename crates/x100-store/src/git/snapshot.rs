use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use x100_core::git::CommitId;

use super::{Git, out, run, run_raw};
use crate::error::{Error, Result, io};

static SERIAL: AtomicU64 = AtomicU64::new(0);

struct TempIndex {
    path: PathBuf,
}

impl TempIndex {
    fn new(worktree: &Path, from_real: bool) -> Result<Self> {
        let gitdir = PathBuf::from(out(
            worktree,
            ["rev-parse", "--path-format=absolute", "--git-dir"],
            &[],
        )?);
        let path = gitdir.join(format!(
            "x100-index-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let real = gitdir.join("index");
        if from_real && real.exists() {
            fs::copy(&real, &path).map_err(io(&path))?;
        }
        Ok(Self { path })
    }

    fn env(&self) -> [(&'static str, &OsStr); 1] {
        [("GIT_INDEX_FILE", self.path.as_os_str())]
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Diff {
    pub files: Vec<Change>,
    pub patch: String,
}

impl Git {
    pub fn checkpoint(&self, worktree: &Path, name: &str) -> Result<CommitId> {
        self.synced(|_| {
            self.require_resolved_head(worktree)?;
            self.take_index(worktree)?;
            self.checkpoint_now(worktree, name)
        })
    }

    fn checkpoint_now(&self, worktree: &Path, name: &str) -> Result<CommitId> {
        ref_name_ok(name)?;
        let tree = working_tree(worktree)?;
        let commit = out(
            worktree,
            ["commit-tree", &tree, "-p", "HEAD", "-m", "x100 checkpoint"],
            &[],
        )?;
        let full = format!("refs/x100/checkpoints/{name}");
        run(&self.project, ["update-ref", &full, &commit], &[])?;
        Ok(CommitId(commit))
    }

    pub fn restore(&self, worktree: &Path, checkpoint: &CommitId) -> Result<()> {
        self.synced(|_| self.restore_now(worktree, checkpoint))
    }

    fn restore_now(&self, worktree: &Path, checkpoint: &CommitId) -> Result<()> {
        let checkpoint = self.resolve_now(&checkpoint.0)?;
        let idx = TempIndex::new(worktree, false)?;
        let env = idx.env();
        run(worktree, ["read-tree", &checkpoint.0], &env)?;
        let others = run(
            worktree,
            ["ls-files", "-z", "--others", "--exclude-standard"],
            &env,
        )?;
        for rel in others.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let rel = String::from_utf8_lossy(rel).into_owned();
            let path = worktree.join(&rel);
            fs::remove_file(&path).map_err(io(&path))?;
            prune_empty_dirs(worktree, path.parent());
        }
        run(worktree, ["checkout-index", "-a", "-f"], &env)?;
        run(worktree, ["reset", "-q"], &[])?;
        Ok(())
    }

    pub fn diff_since(&self, worktree: &Path, checkpoint: &CommitId) -> Result<Diff> {
        self.synced(|_| {
            self.take_index(worktree)?;
            self.diff_since_now(worktree, checkpoint)
        })
    }

    fn diff_since_now(&self, worktree: &Path, checkpoint: &CommitId) -> Result<Diff> {
        let checkpoint = self.resolve_now(&checkpoint.0)?;
        let tree = working_tree(worktree)?;
        let names = run(
            worktree,
            [
                "diff-tree",
                "-r",
                "-z",
                "--no-renames",
                "--name-status",
                &checkpoint.0,
                &tree,
            ],
            &[],
        )?;
        let mut files = Vec::new();
        let mut parts = names.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
        while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
            let kind = match status {
                b"A" => ChangeKind::Added,
                b"D" => ChangeKind::Deleted,
                _ => ChangeKind::Modified,
            };
            files.push(Change {
                path: String::from_utf8_lossy(path).into_owned(),
                kind,
            });
        }
        let patch = run_raw(
            worktree,
            [
                "diff-tree",
                "-r",
                "-p",
                "--no-renames",
                "--no-color",
                &checkpoint.0,
                &tree,
            ],
            &[],
        )?;
        Ok(Diff {
            files,
            patch: String::from_utf8_lossy(&patch.stdout).into_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub path: String,
    pub merge: CommitId,
    pub subject: String,
}

const MERGES_LOOKED_AT: usize = 100;

impl Git {
    pub fn undone_merges(&self, worktree: &Path) -> Result<Vec<Undone>> {
        self.synced(|seen| {
            self.refused(worktree, seen)?;
            self.require_resolved_head(worktree)?;
            self.take_index(worktree)?;
            self.undone_merges_now(worktree)
        })
    }

    fn undone_merges_now(&self, worktree: &Path) -> Result<Vec<Undone>> {
        let tree = working_tree(worktree)?;
        let mut left = raw_changes(worktree, "HEAD", &tree)?;
        if left.is_empty() {
            return Ok(Vec::new());
        }
        let limit = MERGES_LOOKED_AT.to_string();
        let merges = out(
            worktree,
            [
                "rev-list",
                "--first-parent",
                "--merges",
                "-n",
                &limit,
                "HEAD",
            ],
            &[],
        )?;
        let mut undone = Vec::new();
        for merge in merges.lines().filter(|m| !m.is_empty()) {
            if left.is_empty() {
                break;
            }
            let mut by_merge = Vec::new();
            for (path, (before, after)) in raw_changes(worktree, &format!("{merge}^1"), merge)? {
                let Some((head, worktree_has)) = left.remove(&path) else {
                    continue;
                };
                if after == head && before == worktree_has {
                    by_merge.push(path);
                }
            }
            if by_merge.is_empty() {
                continue;
            }
            let subject = out(worktree, ["log", "-1", "--format=%s", merge], &[])?;
            undone.extend(by_merge.into_iter().map(|path| Undone {
                path,
                merge: CommitId(merge.to_owned()),
                subject: subject.clone(),
            }));
        }
        undone.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(undone)
    }
}

fn working_tree(worktree: &Path) -> Result<String> {
    let idx = TempIndex::new(worktree, true)?;
    let env = idx.env();
    super::add_all(worktree, &env)?;
    out(worktree, ["write-tree"], &env)
}

fn prune_empty_dirs(root: &Path, mut dir: Option<&Path>) {
    while let Some(d) = dir {
        if d == root || fs::remove_dir(d).is_err() {
            return;
        }
        dir = d.parent();
    }
}

fn ref_name_ok(name: &str) -> Result<()> {
    let fine = !name.is_empty()
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("..")
        && !name.contains("//")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
        && !name
            .split('/')
            .any(|p| p.starts_with('.') || p.ends_with(".lock"));
    if fine {
        Ok(())
    } else {
        Err(Error::BadName(name.to_owned()))
    }
}

fn raw_changes(
    dir: &Path,
    from: &str,
    to: &str,
) -> Result<std::collections::BTreeMap<String, (String, String)>> {
    let o = run(
        dir,
        ["diff-tree", "-r", "-z", "--no-renames", "--raw", from, to],
        &[],
    )?;
    let mut changes = std::collections::BTreeMap::new();
    let mut parts = o.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
    while let (Some(meta), Some(path)) = (parts.next(), parts.next()) {
        let meta = String::from_utf8_lossy(meta);
        let f: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        if f.len() < 4 {
            continue;
        }
        changes.insert(
            String::from_utf8_lossy(path).into_owned(),
            (format!("{} {}", f[0], f[2]), format!("{} {}", f[1], f[3])),
        );
    }
    Ok(changes)
}
