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
    pub admin: Option<PathBuf>,
    pub repository_objects: PathBuf,
}

const WRITTEN_FILES: &[&str] = &[
    "HEAD",
    "ORIG_HEAD",
    "FETCH_HEAD",
    "MERGE_HEAD",
    "MERGE_MSG",
    "MERGE_MODE",
    "MERGE_RR",
    "AUTO_MERGE",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "REBASE_HEAD",
    "BISECT_LOG",
    "BISECT_START",
    "BISECT_TERMS",
    "BISECT_EXPECTED_REV",
    "BISECT_ANCESTORS_OK",
    "BISECT_NAMES",
    "BISECT_RUN",
    "BISECT_HEAD",
    "index",
    "COMMIT_EDITMSG",
    "packed-refs",
    "packed-refs.new",
];

const WRITTEN_FOLDERS: &[&str] = &[
    "logs",
    "refs",
    "objects",
    "worktrees",
    "rr-cache",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
];

const TEMPORARY_INDEXES: &[&str] = &["index.stash.", "next-index-"];

const KEPT_INSIDE_WRITTEN: &[&str] = &["refs/remotes", "refs/x100", "objects/info"];

fn written_by_name(dir: &Path) -> Vec<Mount> {
    let mut out = Vec::new();
    for f in WRITTEN_FILES {
        out.push(Mount::named(dir.join(f), Access::ReadWrite));
        out.push(Mount::named(
            dir.join(format!("{f}.lock")),
            Access::ReadWrite,
        ));
    }
    for d in WRITTEN_FOLDERS {
        out.push(Mount::named(dir.join(d), Access::ReadWrite));
    }
    for d in KEPT_INSIDE_WRITTEN {
        out.push(Mount::named(dir.join(d), Access::ReadOnly));
    }
    out
}

fn in_place(worktree: &Path, private: &GitPrivate, admin: &Path) -> Vec<Mount> {
    let mut out = vec![
        Mount::read_only(&private.common),
        Mount::read_only(admin),
        Mount::read_only(&private.repository_objects),
    ];
    out.extend(written_by_name(&private.common));
    out.extend(written_by_name(admin));
    for temporary in TEMPORARY_INDEXES {
        out.push(Mount::prefix(admin.join(temporary), Access::ReadWrite));
    }
    out.push(Mount::named(worktree.join(".git"), Access::ReadOnly));
    out
}

pub fn git_paths(
    worktree: &Path,
    private: &GitPrivate,
    sandbox_dir: &Path,
) -> Result<Vec<Mount>, Error> {
    if let Some(admin) = &private.admin {
        return Ok(in_place(worktree, private, admin));
    }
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
