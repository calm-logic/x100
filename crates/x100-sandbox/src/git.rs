//! What of the project's git directory a sandbox needs for git to work on a linked worktree, and
//! what it must not write.

use std::path::{Path, PathBuf};

use crate::{Access, Error, Mount, io};

/// What of the project's repository a sandbox writes instead of the repository itself: made by
/// the daemon's git (`x100_store::git::Git::private_for`), which takes what is written there into
/// the repository before it reads or moves the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPrivate {
    /// The git directory the sandbox's git takes for the repository's common one, writable for private config and scratch worktrees.
    pub common: PathBuf,
    /// Its new objects, read-write.
    pub objects: PathBuf,
    /// Their `info`, read-only, whose `alternates` names `shared`.
    pub info: PathBuf,
    /// Where the repository's own objects are shown, read-only.
    pub shared: PathBuf,
    /// Its refs, the branch's own among them, read-write.
    pub refs: PathBuf,
    /// Their logs, read-write.
    pub logs: PathBuf,
    /// A file naming `common`, shown in place of the worktree's `commondir`.
    pub commondir: PathBuf,
}

/// The paths that let git inside the sandbox read the project and commit on `worktree`'s branch,
/// and nothing more.
///
/// A linked worktree keeps its index and `HEAD` in an administrative directory of the project's
/// git directory, which names the repository's common directory in its `commondir`. Inside, that
/// `commondir` names `private.common` instead: a git directory x100 owns, so nothing of the
/// repository's own git directory is shown or written but its objects, read-only, as the only
/// alternate of the private ones. No mount point is under a path the builder's own git removes
/// or renames over, as `pack-refs` does to an empty `refs/heads/x100` and `git config` to `config`,
/// which would detach the mount in every sandbox. The administrative directory is read-write, for
/// what git writes there (the index, `HEAD`, `ORIG_HEAD`, `logs/`, a rebase's state), with the
/// files the daemon's own git reads to find the repository (the worktree's `.git`, the directory's
/// `gitdir`) and its per-worktree configuration (`config.worktree`, made empty) read-only. Each of
/// those must be a file of its own, never a link, which a bind would follow.
///
/// Known limits: every committed object of the project is readable. A worktree that is a whole
/// repository of its own is the agent's own and needs nothing.
pub fn git_paths(
    worktree: &Path,
    private: &GitPrivate,
    sandbox_dir: &Path,
) -> Result<Vec<Mount>, Error> {
    let marker = worktree.join(".git");
    if marker.is_dir() {
        return Ok(Vec::new());
    }
    let own_file = |p: &Path| -> Result<(), Error> {
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.file_type().is_file() => Ok(()),
            _ => Err(Error::Spec(format!(
                "{} is not a file of its own, so no sandbox is made over it",
                p.display()
            ))),
        }
    };
    own_file(&marker)?;
    let read = |p: &Path| {
        std::fs::read_to_string(p)
            .map(|s| s.trim().to_owned())
            .map_err(io(format!("reading {}", p.display())))
    };
    let text = read(&marker)?;
    let admin = text
        .strip_prefix("gitdir:")
        .map(|s| absolute(worktree, s.trim()))
        .ok_or_else(|| Error::Spec(format!("{} is not a worktree link", marker.display())))?;
    let common = match read(&admin.join("commondir")) {
        Ok(rel) => absolute(&admin, &rel),
        Err(_) => admin.clone(),
    };
    if admin == common {
        return Err(Error::Spec(format!(
            "{} is not a linked worktree",
            worktree.display()
        )));
    }
    for file in ["commondir", "gitdir"] {
        own_file(&admin.join(file))?;
    }
    // Git reads a per-worktree configuration here when the repository enables
    // `extensions.worktreeConfig`; an empty one, read-only, leaves nothing to plant. What is
    // there instead, a link above all, is replaced, never written through.
    let config = admin.join("config.worktree");
    let empty_file =
        std::fs::symlink_metadata(&config).is_ok_and(|m| m.file_type().is_file() && m.len() == 0);
    if !empty_file {
        match std::fs::symlink_metadata(&config) {
            Ok(m) if m.file_type().is_dir() => std::fs::remove_dir_all(&config),
            Ok(_) => std::fs::remove_file(&config),
            Err(_) => Ok(()),
        }
        .map_err(io(format!("removing {}", config.display())))?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&config)
            .map_err(io(format!("making {}", config.display())))?;
    }
    // A scratch checkout under the sandbox's tmp disappears on destroy. Remove its
    // registration with it without running host git on the scratch metadata.
    let worktrees = sandbox_dir.join("git-worktrees");
    std::fs::create_dir_all(&worktrees).map_err(io(format!("creating {}", worktrees.display())))?;
    Ok(vec![
        Mount::read_write(&private.common),
        Mount::bound(
            worktrees,
            private.common.join("worktrees"),
            Access::ReadWrite,
        ),
        Mount::read_write(&private.objects),
        Mount::read_only(&private.info),
        Mount::read_write(&private.refs),
        // x100's own refs, the checkpoints among them, are the daemon's.
        Mount::read_only(private.refs.join("x100")),
        Mount::bound(
            private.common.with_file_name("upstream"),
            private.common.join("upstream"),
            Access::ReadOnly,
        ),
        Mount::bound(
            private.common.with_file_name("upstream-names"),
            private.refs.join("remotes"),
            Access::ReadOnly,
        ),
        Mount::read_write(&private.logs),
        Mount::bound(common.join("objects"), &private.shared, Access::ReadOnly),
        Mount::read_write(&admin),
        Mount::bound(
            &private.commondir,
            admin.join("commondir"),
            Access::ReadOnly,
        ),
        Mount::read_only(admin.join("gitdir")),
        Mount::read_only(config),
        Mount::read_only(&marker),
    ])
}

/// What of a whole repository's own `.git` a sandbox over its checkout shows, as a preview's
/// does: nothing, so nothing run there can change the repository, plant a hook the builder's own
/// git would run, or read a remote's address. The `.git` directory itself is the mount point,
/// which the builder's git never removes.
pub fn repo_paths(checkout: &Path) -> Vec<Mount> {
    let git = checkout.join(".git");
    if git.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        vec![Mount::hidden(git)]
    } else {
        Vec::new()
    }
}

/// Resolved, so that `commondir`'s `../..` does not make a parent sort after its children.
fn absolute(base: &Path, p: &str) -> PathBuf {
    let joined = base.join(p);
    joined.canonicalize().unwrap_or(joined)
}
