//! The builder's paths outside the project, on the file system: looking at one before it is
//! granted, and what every sandbox of a project is shown besides its worktree (R16).

use std::path::{Path, PathBuf};

use x100_core::access::{Access, COUNTED, Found, Mention, PathKind, expand, mention, refusal};
use x100_core::fold::ProjectState;
use x100_sandbox::Mount;

/// What no grant may show besides credentials, each with how the builder is told of it.
#[derive(Debug, Clone, Default)]
pub struct Private(pub Vec<(PathBuf, &'static str)>);

impl Private {
    /// The same, with the project's own folder, which its agents see through their worktrees.
    pub(crate) fn with_project(&self, state: &ProjectState) -> Private {
        let mut out = self.clone();
        if let Some(code) = state.project().and_then(|p| p.code_dir.clone()) {
            out.0.push((code, "the project's own folder"));
        }
        out
    }
}

/// The builder's home, as the daemon's environment names it.
pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Where `written` leads and what is there, or why it can never be granted: it is not an
/// absolute path or one under `~`, does not exist, or is, holds or sits in a credential location
/// or something `private` names, as written or once its links are resolved. Blocks on the file
/// system.
pub(crate) fn look(written: &str, private: &Private) -> Result<Found, String> {
    let home = home();
    if !(written == "~" || written.starts_with("~/") || written.starts_with('/')) {
        return Err(format!(
            "{written} is not a path x100 can grant: name it from the root, /like/this, or from \
             your home, ~/like/this"
        ));
    }
    let path = expand(written, &home);
    if let Some(why) = refusal(&path, &home, &private.0) {
        return Err(why);
    }
    let real = path
        .canonicalize()
        .map_err(|e| format!("{written} cannot be granted: {e}"))?;
    let real_home = home.canonicalize().unwrap_or(home);
    let real_private: Vec<(PathBuf, &str)> = private
        .0
        .iter()
        .map(|(p, what)| (p.canonicalize().unwrap_or_else(|_| p.clone()), *what))
        .collect();
    if let Some(why) = refusal(&real, &real_home, &real_private) {
        return Err(format!("{written} leads to {}: {why}", real.display()));
    }
    let meta = std::fs::metadata(&real).map_err(|e| format!("{written}: {e}"))?;
    let kind = if meta.is_dir() {
        PathKind::Folder
    } else if meta.is_file() {
        PathKind::File
    } else {
        return Err(format!("{written} is neither a file nor a folder"));
    };
    let (bytes, files, counted_all) = match kind {
        PathKind::File => (meta.len(), 1, true),
        PathKind::Folder => count(&real),
    };
    let repository = real.ancestors().any(|a| a.join(".git").exists());
    Ok(Found {
        path: real,
        kind,
        bytes,
        files,
        counted_all,
        repository,
    })
}

/// Why `m`, a mention without quotes, cannot be taken as it reads: a longer path it could also be
/// read as, with the words after it, exists too. Blocks on the file system.
pub(crate) fn ambiguous(m: &Mention) -> Option<String> {
    let home = home();
    let other = m
        .longer
        .iter()
        .find(|l| std::fs::symlink_metadata(expand(l, &home)).is_ok())?;
    let quoted = mention(Path::new(other)).unwrap_or_else(|| format!("@\"{other}\""));
    Some(format!(
        "{} ends at the space, but {other} exists too, so x100 does not guess which you mean: \
         write the path in quotes, as {quoted}",
        m.written
    ))
}

/// The bytes and the number of files under `dir`, links not followed, up to [`COUNTED`] files.
fn count(dir: &Path) -> (u64, u64, bool) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                todo.push(entry.path());
            } else if meta.is_file() {
                files += 1;
                bytes += meta.len();
                if files >= COUNTED {
                    return (bytes, files, false);
                }
            }
        }
    }
    (bytes, files, true)
}

/// What every agent's sandbox of the project shows besides its worktree, and so the check's and
/// the objective's: the builder's setup read-only, then each grant as granted, so a grant of a
/// path the setup also shows is writable when it says so. Only what exists.
pub(crate) fn mounts(state: &ProjectState) -> Vec<Mount> {
    let shown = state
        .project()
        .map(|p| p.settings.sandbox.show.clone())
        .unwrap_or_default();
    shown
        .into_iter()
        .map(Mount::read_only)
        .chain(state.grants().map(|g| match g.grant.access {
            Access::Read => Mount::read_only(&g.grant.path),
            Access::ReadWrite => Mount::read_write(&g.grant.path),
        }))
        .filter(|m| m.path.exists())
        .collect()
}
