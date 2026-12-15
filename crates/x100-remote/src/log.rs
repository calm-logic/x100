use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::script::nonce;

const PREFIX: &str = "log-";
const STALE: Duration = Duration::from_secs(48 * 60 * 60);

#[derive(Debug)]
pub(crate) struct Log {
    path: PathBuf,
}

impl Log {
    pub(crate) fn in_folder(folder: &Path) -> Self {
        Self {
            path: folder.join(format!("{PREFIX}{}", nonce())),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn hosts(&self) -> PathBuf {
        self.path.with_extension("hosts")
    }

    pub(crate) fn said(&self) -> String {
        let bytes = fs::read(&self.path).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.hosts());
    }
}

pub(crate) fn remove_stale(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let age = entry
            .metadata()
            .and_then(|found| found.modified())
            .ok()
            .and_then(|when| when.elapsed().ok());
        let is_log = entry.file_name().to_string_lossy().starts_with(PREFIX);
        if is_log && age.is_some_and(|age| age > STALE) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
