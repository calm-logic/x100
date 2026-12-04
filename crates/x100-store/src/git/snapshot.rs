//! Checkpoints: the working files of a worktree, frozen in a commit under `refs/x100/`.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use x100_core::git::CommitId;

use super::{Git, name_ok, out, run, run_raw};
use crate::error::{Error, Result, io};

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// A private copy of a worktree's index. Git operations that would change the real index change
/// this one instead, and it is deleted on drop.
struct TempIndex {
    path: PathBuf,
}

impl TempIndex {
    /// `from_real` starts from the worktree's current index, which keeps git's record of file
    /// timestamps so unchanged files are not read again.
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

/// What changed in a worktree since a checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Diff {
    pub files: Vec<Change>,
    /// A unified diff. Binary files appear as a line saying they differ.
    pub patch: String,
}

impl Git {
    /// Commits everything in `worktree` (staged, unstaged and untracked changes, deletions, modes)
    /// to `refs/x100/checkpoints/<name>` and returns the commit. The commit's parent is the
    /// worktree's current commit, so the objects stay reachable and a diff against the branch is
    /// meaningful. The branch, the real index and the working files are not touched. Ignored files
    /// are left out, as git leaves them out, and so is what [`super::LEFT_OUT`] names.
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

    /// Makes the working files of `worktree` exactly those of `checkpoint`: files it lacks are
    /// removed (untracked ones included), the rest are written with their modes. Ignored files are
    /// left alone. The branch does not move; the index is reset to the branch's commit, because a
    /// checkpoint does not record what was staged.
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

    /// What `worktree` has changed since `checkpoint`.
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

/// A file that committing a worktree now would put back as it was before a merge into its branch:
/// the merge changed it, nothing in the branch changed it since, and the worktree has it as it was
/// before the merge. Such a commit undoes merged work without a word, as a worktree reset to an
/// older commit does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub path: String,
    /// The merge whose change to the file it undoes.
    pub merge: CommitId,
    /// The merge's subject line.
    pub subject: String,
}

/// How many of the branch's latest merges [`Git::undone_merges`] looks at.
const MERGES_LOOKED_AT: usize = 100;

impl Git {
    /// What committing `worktree` now would undo of the merges into its branch, file by file: see
    /// [`Undone`]. Each changed file is held to the latest merge on the branch's first-parent line
    /// that changed it, so a file changed again since that merge is not counted. A sandbox tip the
    /// daemon refused is an error, as the commit would be, not a comparison. Only reads.
    pub fn undone_merges(&self, worktree: &Path) -> Result<Vec<Undone>> {
        self.synced(|seen| {
            // A sandbox tip the daemon refused to take is not the branch: the worktree would be
            // compared with an older tip that still holds what the sandbox dropped. Say why.
            self.refused(worktree, seen)?;
            self.require_resolved_head(worktree)?;
            self.take_index(worktree)?;
            self.undone_merges_now(worktree)
        })
    }

    fn undone_merges_now(&self, worktree: &Path) -> Result<Vec<Undone>> {
        let tree = working_tree(worktree)?;
        // Each changed file as the branch has it and as the worktree would commit it.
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

    /// Makes `into`, which must not exist, a repository of its own whose one commit holds the
    /// files of `commit`, as a lab run starts from. The project is only read: the index used
    /// lives under `into`, and no ref, object or index of the project's is written.
    pub fn export(&self, commit: &CommitId, into: &Path) -> Result<()> {
        name_ok(&commit.0)?;
        fs::create_dir(into).map_err(io(into))?;
        run(into, ["init", "-q", "-b", "main"], &[])?;
        let index = into.join(".git").join("x100-export-index");
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        run(&self.project, ["read-tree", &commit.0], &env)?;
        let mut prefix = into.as_os_str().to_owned();
        prefix.push("/");
        let mut arg = std::ffi::OsString::from("--prefix=");
        arg.push(&prefix);
        run(
            &self.project,
            [OsStr::new("checkout-index"), OsStr::new("-a"), &arg],
            &env,
        )?;
        let _ = fs::remove_file(&index);
        run(into, ["add", "-A"], &[])?;
        let message = format!("x100 lab: the files of {}", commit.0);
        run(into, ["commit", "-q", "--allow-empty", "-m", &message], &[])?;
        Ok(())
    }
}

/// The tree of everything in the worktree, written without touching its index, but what
/// [`super::LEFT_OUT`] names, as x100's commits leave it out.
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

/// The files that differ between two trees, each with its mode and blob in `from` and in `to`, an
/// absent file as git's all-zero id. Renames are not looked for, so a moved file is a deletion and
/// an addition.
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
        // `:<mode> <mode> <blob> <blob> <status>`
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
