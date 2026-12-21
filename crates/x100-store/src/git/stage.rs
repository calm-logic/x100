use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::private::piped;
use super::{Git, out, run};
use crate::error::{Result, io};

static SERIAL: AtomicU64 = AtomicU64::new(0);

pub(super) struct OwnIndex {
    path: PathBuf,
}

impl OwnIndex {
    pub(super) fn env(&self) -> [(&'static str, &OsStr); 1] {
        [("GIT_INDEX_FILE", self.path.as_os_str())]
    }
}

impl Drop for OwnIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) struct IndexLock {
    real: PathBuf,
    lock: PathBuf,
    file: fs::File,
    held: bool,
}

impl IndexLock {
    pub(super) fn take(worktree: &Path) -> Result<Self> {
        let real = index_of(worktree)?;
        let lock = real.with_file_name("index.lock");
        let file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(io(&lock))?;
        Ok(Self {
            real,
            lock,
            file,
            held: true,
        })
    }

    pub(super) fn replace_with(mut self, index: &OwnIndex) -> Result<()> {
        let bytes = fs::read(&index.path).map_err(io(&index.path))?;
        self.file.write_all(&bytes).map_err(io(&self.lock))?;
        fs::rename(&self.lock, &self.real).map_err(io(&self.real))?;
        self.held = false;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if self.held {
            let _ = fs::remove_file(&self.lock);
        }
    }
}

impl Git {
    pub(super) fn empty_index(&self) -> Result<OwnIndex> {
        let dir = self.project.join(".x100/index");
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        Ok(OwnIndex {
            path: dir.join(format!(
                "{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            )),
        })
    }

    pub(super) fn stage(&self, worktree: &Path) -> Result<OwnIndex> {
        let index = self.empty_index()?;
        let real = index_of(worktree)?;
        if fs::symlink_metadata(&real).is_ok_and(|m| m.is_file()) {
            fs::copy(&real, &index.path).map_err(io(&index.path))?;
        }
        let nested = nested_repositories(worktree, &index)?;
        let names: Vec<u8> = nested
            .keys()
            .flat_map(|p| [p, &b"\0"[..]].concat())
            .collect();
        if !names.is_empty() {
            piped(
                worktree,
                &["update-index", "--force-remove", "-z", "--stdin"],
                &index.env(),
                &names,
            )?;
        }
        super::add_all(worktree, &index.env())?;
        for (path, id) in &nested {
            keep_if_not_checked_out(worktree, &index, path, id)?;
        }
        Ok(index)
    }
}

fn index_of(worktree: &Path) -> Result<PathBuf> {
    let gitdir = out(
        worktree,
        ["rev-parse", "--path-format=absolute", "--git-dir"],
        &[],
    )?;
    Ok(PathBuf::from(gitdir).join("index"))
}

fn nested_repositories(worktree: &Path, index: &OwnIndex) -> Result<BTreeMap<Vec<u8>, String>> {
    let listed = run(worktree, ["ls-files", "-s", "-z"], &index.env())?.stdout;
    Ok(listed
        .split(|b| *b == 0)
        .filter(|e| e.starts_with(b"160000 "))
        .filter_map(|e| {
            let tab = e.iter().position(|b| *b == b'\t')?;
            let id = String::from_utf8_lossy(&e[..tab])
                .split(' ')
                .nth(1)?
                .to_owned();
            Some((e[tab + 1..].to_vec(), id))
        })
        .collect())
}

fn keep_if_not_checked_out(worktree: &Path, index: &OwnIndex, path: &[u8], id: &str) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let at = worktree.join(OsStr::from_bytes(path));
    if !fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    let mut only = b":(literal)".to_vec();
    only.extend(path);
    let there = run(
        worktree,
        [
            OsStr::new("ls-files"),
            OsStr::new("-z"),
            OsStr::new("--"),
            OsStr::from_bytes(&only),
        ],
        &index.env(),
    )?;
    if !there.stdout.is_empty() {
        return Ok(());
    }
    let mut entry = format!("160000 {id}\t").into_bytes();
    entry.extend(path);
    entry.push(0);
    piped(
        worktree,
        &["update-index", "-z", "--index-info"],
        &index.env(),
        &entry,
    )
    .map(drop)
}
