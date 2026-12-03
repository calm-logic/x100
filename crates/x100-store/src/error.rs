use std::path::PathBuf;

use x100_core::fold::FoldError;

// The fold errors are boxed so that `Result<_, Error>` stays small for every caller.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The fold refused the event, so nothing was written. The log is unchanged.
    #[error("event refused: {0}")]
    Rejected(Box<FoldError>),
    /// Folding the stored log failed, so the database is damaged. `0` names the event by its
    /// sequence number and the record it is about.
    #[error("the stored log is corrupt: {0}")]
    Corrupt(Box<FoldError>),
    /// A stored row would not parse back into its type.
    #[error("row {row} of {table} cannot be read: {source}")]
    Undecodable {
        table: &'static str,
        row: u64,
        source: serde_json::Error,
    },
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Another process has this store open. Two writers would each fold their own copy of the log.
    #[error("{0} is open in another process")]
    Locked(PathBuf),
    /// The lock path is a symlink, or a file with more than one hard link. Closing a second
    /// descriptor to the same file would release the process's record lock, so it is refused.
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
    /// `said` is what git said, its standard error and then its standard output, since some
    /// failures ("nothing to commit") give their reason only there, with secrets cut.
    #[error("git {args}: {said}")]
    Git { args: String, said: String },
    /// An entry was appended whose source is stored already, where the caller meant to append
    /// one that is new. What may arrive twice goes through `Transcripts::admit`.
    #[error("an entry of source {0} is stored already")]
    AlreadyStored(String),
    #[error("a worktree already exists at {0}")]
    WorktreeExists(PathBuf),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}
