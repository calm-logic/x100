use std::path::Path;

use x100_core::repo_file::{self, PathRefused, credential_file};
use x100_proto::{EntryKind, Folder, FolderEntry, ListFolder, ReadFrom, RpcError};
use x100_store::Git;
use x100_store::git::Entry;

use super::paths::{Place, inside_worktree, main_head, not_found, place, refused, worktree_source};
use super::{blocking, project};
use crate::hub::Hub;

const ENTRIES_MAX: usize = 2_000;

type Listed = Vec<(String, EntryKind)>;

pub async fn list(hub: &Hub, p: ListFolder) -> Result<Folder, RpcError> {
    let store = project(hub, p.project)?;
    let place = store.log.with_state(|s| place(s, p.from))?;
    blocking(move || list_at(&place, &p)).await
}

fn list_at(place: &Place, p: &ListFolder) -> Result<Folder, RpcError> {
    let path = match repo_file::relative(&p.path) {
        Err(PathRefused::Empty) => String::new(),
        plain => plain.map_err(|e| refused(e, &p.path))?,
    };
    let Some(dir) = &place.worktree else {
        let commit = main_head(&place.git)?;
        let listed = on_main(place, &commit, &path)?;
        return Ok(folder(path, ReadFrom::Main { commit }, listed));
    };
    let (path, listed) = in_worktree(&place.git, dir, &path)?;
    Ok(folder(path, worktree_source(p.from), listed))
}

fn on_main(
    place: &Place,
    commit: &x100_core::git::CommitId,
    path: &str,
) -> Result<Listed, RpcError> {
    let unread = |e: x100_store::Error| not_found(e.to_string());
    if !path.is_empty() {
        let found = place
            .git
            .entries(&commit.0, &[path.to_owned()])
            .map_err(unread)?;
        if !matches!(found.get(path), Some(Entry::Dir)) {
            return Err(not_found(format!("main has no folder {path}")));
        }
    }
    Ok(place
        .git
        .folder(commit, path)
        .map_err(unread)?
        .into_iter()
        .map(|(name, entry)| {
            let kind = match entry {
                Entry::Dir => EntryKind::Folder,
                Entry::File { .. } => EntryKind::File,
                Entry::Link => EntryKind::Link,
                Entry::Submodule => EntryKind::Submodule,
            };
            (name, kind)
        })
        .collect())
}

fn in_worktree(git: &Git, dir: &Path, path: &str) -> Result<(String, Listed), RpcError> {
    let (path, real) = if path.is_empty() {
        (String::new(), dir.to_path_buf())
    } else {
        inside_worktree(dir, path, path)?
    };
    let shown = if path.is_empty() {
        "the top folder"
    } else {
        path.as_str()
    };
    let submodules = git.submodules(dir).unwrap_or_default();
    let is_submodule = |path: &Path| path.to_str().is_some_and(|p| submodules.contains(p));
    if Path::new(&path).ancestors().any(is_submodule) {
        return Err(not_found(format!(
            "{path} belongs to a submodule, which is not listed"
        )));
    }
    let entries = std::fs::read_dir(&real)
        .map_err(|_| not_found(format!("the worktree has no folder {shown}")))?;
    let listed = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let kind = entry.file_type().ok()?;
            let kind = if kind.is_symlink() {
                EntryKind::Link
            } else if kind.is_dir() && is_submodule(&Path::new(&path).join(&name)) {
                EntryKind::Submodule
            } else if kind.is_dir() {
                EntryKind::Folder
            } else if kind.is_file() {
                EntryKind::File
            } else {
                return None;
            };
            Some((name, kind))
        })
        .collect();
    Ok((path, listed))
}

fn folder(path: String, read_from: ReadFrom, listed: Listed) -> Folder {
    let is_own = |name: &str| {
        name.eq_ignore_ascii_case(".git") || (path.is_empty() && name.eq_ignore_ascii_case(".x100"))
    };
    let (credentials, mut entries): (Listed, Listed) = listed
        .into_iter()
        .filter(|(name, _)| !is_own(name))
        .partition(|(name, _)| credential_file(&format!("{path}/{name}")).is_some());
    entries.sort_by_cached_key(|(name, kind)| {
        (
            *kind != EntryKind::Folder,
            name.to_lowercase(),
            name.clone(),
        )
    });
    let cut = entries.len() > ENTRIES_MAX;
    entries.truncate(ENTRIES_MAX);
    Folder {
        path,
        read_from,
        entries: entries
            .into_iter()
            .map(|(name, kind)| FolderEntry { name, kind })
            .collect(),
        withheld: u32::try_from(credentials.len()).unwrap_or(u32::MAX),
        cut,
    }
}
