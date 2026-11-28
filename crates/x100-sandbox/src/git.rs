//! What of the project's git directory a sandbox needs for git to work on a linked worktree, and
//! what it must not write.

use std::path::{Path, PathBuf};

use crate::{Access, Error, Mount, io};

/// What of the project's repository a sandbox writes instead of the repository itself: made by
/// the daemon's git (`x100_store::git::Git::private_for`), which takes what is written there into
/// the repository before it reads or moves the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPrivate {
    /// New objects, shown at the repository's `objects`.
    pub objects: PathBuf,
    /// Their `info`, shown read-only, whose `alternates` names `shared`.
    pub info: PathBuf,
    /// Where the repository's own objects are shown, read-only.
    pub shared: PathBuf,
    /// The branch's ref alone, shown in place of the directory that holds it.
    pub refs: PathBuf,
    /// The branch's reflog, likewise.
    pub logs: PathBuf,
    /// The repository's configuration with only what git needs to open it.
    pub config: PathBuf,
}

/// The paths that let git inside the sandbox read the project and commit on `worktree`'s branch,
/// and nothing more.
///
/// A linked worktree keeps its index and `HEAD` in an administrative directory of the project's
/// git directory, and its objects and refs in the project's git directory itself. So: the git
/// directory read-only, with its `config` replaced by `private.config` and its hooks hidden; the
/// repository's objects read-only, as the only alternate of a private object directory shown in
/// their place, where new objects go; the directory that holds the branch's ref, and its log,
/// replaced by private ones holding that ref alone, so no other branch can be moved or seen
/// there; the worktree's administrative directory read-write, but the links that say which
/// repository the worktree belongs to (its `.git` file, the directory's `commondir` and `gitdir`)
/// and its per-worktree `config.worktree` read-only, since the daemon's own git reads them
/// outside the sandbox.
///
/// Known limits: every committed object of the project is readable, other agents' committed
/// work included, and so is `packed-refs`. A worktree that is a whole repository of its own is
/// [`repo_paths`].
pub fn git_paths(worktree: &Path, private: &GitPrivate) -> Result<Vec<Mount>, Error> {
    let marker = worktree.join(".git");
    if marker.is_dir() {
        return repo_paths(worktree, &private.config);
    }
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
    let head = read(&admin.join("HEAD"))?;
    let branch_dir = head
        .strip_prefix("ref: ")
        .and_then(|r| Path::new(r).parent().map(Path::to_path_buf))
        .ok_or_else(|| Error::Spec(format!("{} is not on a branch", worktree.display())))?;
    // Their mount points, which nothing could make under the read-only git directory.
    for d in [
        common.join(&branch_dir),
        common.join("logs").join(&branch_dir),
    ] {
        std::fs::create_dir_all(&d).map_err(io(format!("making {}", d.display())))?;
    }
    let objects = common.join("objects");
    let mut paths = vec![
        Mount::read_only(&common),
        Mount::bound(&private.objects, &objects, Access::ReadWrite),
        Mount::bound(&private.info, objects.join("info"), Access::ReadOnly),
        Mount::bound(&objects, &private.shared, Access::ReadOnly),
        Mount::bound(&private.refs, common.join(&branch_dir), Access::ReadWrite),
        Mount::bound(
            &private.logs,
            common.join("logs").join(&branch_dir),
            Access::ReadWrite,
        ),
        Mount::bound(&private.config, common.join("config"), Access::ReadOnly),
        Mount::read_only(&marker),
    ];
    paths.extend(hooks(&common));
    if admin != common {
        paths.push(Mount::read_write(&admin));
        for link in ["commondir", "gitdir"] {
            let file = admin.join(link);
            if file.is_file() {
                paths.push(Mount::read_only(file));
            }
        }
        // Git reads a per-worktree configuration here when the repository enables
        // `extensions.worktreeConfig`; an empty one, read-only, leaves nothing to plant.
        let config = admin.join("config.worktree");
        if !config.exists() {
            std::fs::write(&config, "").map_err(io(format!("making {}", config.display())))?;
        }
        paths.push(Mount::read_only(config));
    }
    Ok(paths)
}

/// What of a whole repository's own `.git` a sandbox over its checkout shows, as a preview's
/// does: all of it read-only, with `config` replaced by `config` and the hooks hidden, so nothing
/// run there can change the repository, plant a hook the builder's own git would run, or read a
/// remote's address.
pub fn repo_paths(checkout: &Path, config: &Path) -> Result<Vec<Mount>, Error> {
    let git = checkout.join(".git");
    if !git.is_dir() {
        return Ok(Vec::new());
    }
    let mut paths = vec![
        Mount::read_only(&git),
        Mount::bound(config, git.join("config"), Access::ReadOnly),
    ];
    paths.extend(hooks(&git));
    Ok(paths)
}

fn hooks(git: &Path) -> Option<Mount> {
    let hooks = git.join("hooks");
    hooks
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
        .then(|| Mount::hidden(hooks))
}

/// Resolved, so that `commondir`'s `../..` does not make a parent sort after its children.
fn absolute(base: &Path, p: &str) -> PathBuf {
    let joined = base.join(p);
    joined.canonicalize().unwrap_or(joined)
}
