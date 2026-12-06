use std::path::{Path, PathBuf};

use crate::{Access, Error, Mount, io};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPrivate {
    pub common: PathBuf,
    pub objects: PathBuf,
    pub info: PathBuf,
    pub shared: PathBuf,
    pub refs: PathBuf,
    pub logs: PathBuf,
    pub commondir: PathBuf,
}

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

pub fn repo_paths(checkout: &Path) -> Vec<Mount> {
    let git = checkout.join(".git");
    if git.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        vec![Mount::hidden(git)]
    } else {
        Vec::new()
    }
}

fn absolute(base: &Path, p: &str) -> PathBuf {
    let joined = base.join(p);
    joined.canonicalize().unwrap_or(joined)
}
