use std::path::PathBuf;

use x100_core::fold::FoldError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("event refused: {0}")]
    Rejected(Box<FoldError>),
    #[error("the stored log is corrupt: {0}")]
    Corrupt(Box<FoldError>),
    #[error("row {row} of {table} cannot be read: {source}")]
    Undecodable {
        table: &'static str,
        row: u64,
        source: serde_json::Error,
    },
    #[error("row {row} of {table} holds `{value}` in {column}, which cannot be read")]
    BadValue {
        table: &'static str,
        row: u64,
        column: &'static str,
        value: String,
    },
    #[error("{0}: its thread items are refused")]
    Fenced(x100_core::run::Fenced),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0} is open in another process")]
    Locked(PathBuf),
    #[error(
        "the lock path {0} is a link (or has several hard links); remove the link and start again"
    )]
    LockIsLink(PathBuf),
    #[error("the database was written by a newer x100 (schema {0})")]
    NewerSchema(i64),
    #[error("no file stored under {0}")]
    NoSuchFile(String),
    #[error("`{0}` is not a content hash")]
    BadHash(String),
    #[error("`{0}` is not a usable name")]
    BadName(String),
    #[error("git {args}: {said}")]
    Git { args: String, said: String },
    #[error("a worktree already exists at {0}")]
    WorktreeExists(PathBuf),
    #[error("{0}")]
    BadQuery(String),
    #[cfg(feature = "testing")]
    #[error("injected fault: {0}")]
    InjectedFault(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}
