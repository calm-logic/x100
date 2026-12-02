//! Opening a SQLite file the way every store here wants it.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use rusqlite::Connection;

use crate::error::{Error, Result, io};

const SCHEMA: i64 = 1;

/// How hard a commit is flushed. Events use `Full`, so a committed event survives a power cut as
/// well as a killed process. Transcripts use `Normal`, which in WAL mode survives a killed process
/// but may lose the last few entries to a power cut, and costs no fsync per streamed token.
#[derive(Clone, Copy)]
pub(crate) enum Durability {
    Full,
    Normal,
}

pub(crate) fn connect(path: &std::path::Path, durability: Durability) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    // journal_mode returns a row, so it cannot go through execute_batch's silent path.
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    let sync = match durability {
        Durability::Full => "FULL",
        Durability::Normal => "NORMAL",
    };
    conn.execute_batch(&format!("PRAGMA synchronous = {sync};"))?;
    Ok(conn)
}

/// Creates the tables in `schema` once and refuses a database a newer x100 wrote.
pub(crate) fn migrate(conn: &Connection, schema: &str) -> Result<()> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA {
        return Err(Error::NewerSchema(found));
    }
    conn.execute_batch(schema)?;
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA};"))?;
    Ok(())
}

// Lock paths held in this process. F_SETLK is per-process (not per open-file description):
// if two fds for the same inode are open in the same process and one closes, POSIX releases
// all of this process's record locks for the file. HELD refuses a second Lock::take for the
// same path, so no second fd for the locked inode is ever opened here.
static HELD: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// An exclusive claim on a store, released when the process ends however it ends. A killed
/// process cannot leave it behind, which a lock file's mere existence would.
///
/// Uses a POSIX record lock (`fcntl(2)` `F_SETLK`). Unlike `flock(2)`, this lock belongs to
/// the process rather than the open-file description: a child that `fork(2)`s from the daemon
/// does not inherit it, so a killed daemon cannot leave the lock held by a half-forked child
/// waiting to `exec(2)`. The lock is released when the process terminates or when the last fd
/// for the file closes; `HELD` ensures only one fd for each lock path is ever open here.
pub(crate) struct Lock {
    path: PathBuf,
    _file: File,
}

impl Lock {
    pub(crate) fn take(path: PathBuf) -> Result<Lock> {
        let mut held = HELD.lock().expect("lock registry poisoned");
        if held.contains(&path) {
            return Err(Error::Locked(path));
        }
        // Refuse symlinks and multiply-linked files before opening. A second open of the same
        // inode via an alias would create a second fd; closing that fd releases this process's
        // record lock (POSIX: released when any fd for the file closes in this process).
        if std::fs::symlink_metadata(&path)
            .map(|m| !m.file_type().is_file() || m.nlink() > 1)
            .unwrap_or(false)
        {
            return Err(Error::LockIsLink(path));
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        // Re-check after open: file may have been replaced between stat and open.
        {
            let meta = file.metadata().map_err(io(&path))?;
            if meta.nlink() > 1 {
                return Err(Error::LockIsLink(path));
            }
        }
        // F_SETLK: set an exclusive write lock without blocking. Returns EACCES or EAGAIN
        // when another process holds a conflicting lock.
        let lk = nix::libc::flock {
            l_type: nix::libc::F_WRLCK as nix::libc::c_short,
            l_whence: nix::libc::SEEK_SET as nix::libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        match nix::fcntl::fcntl(file.as_raw_fd(), nix::fcntl::FcntlArg::F_SETLK(&lk)) {
            Ok(_) => {}
            Err(nix::errno::Errno::EACCES) | Err(nix::errno::Errno::EAGAIN) => {
                return Err(Error::Locked(path));
            }
            Err(e) => {
                return Err(Error::Io {
                    path,
                    source: e.into(),
                });
            }
        }
        held.insert(path.clone());
        Ok(Lock { path, _file: file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Ok(mut held) = HELD.lock() {
            held.remove(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;

    #[test]
    fn a_second_take_on_the_same_path_in_the_same_process_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lock");
        let _first = Lock::take(path.clone()).expect("first take");
        assert!(matches!(Lock::take(path), Err(Error::Locked(_))));
    }

    #[test]
    fn a_symlink_to_the_lock_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real_path = dir.path().join("real.lock");
        let link_path = dir.path().join("link.lock");
        std::fs::File::create(&real_path).unwrap();
        std::os::unix::fs::symlink(&real_path, &link_path).unwrap();
        assert!(matches!(Lock::take(link_path), Err(Error::LockIsLink(_))));
    }

    #[test]
    fn a_hardlinked_lock_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real_path = dir.path().join("real.lock");
        let hard_path = dir.path().join("hard.lock");
        std::fs::File::create(&real_path).unwrap();
        std::fs::hard_link(&real_path, &hard_path).unwrap();
        assert!(matches!(Lock::take(real_path), Err(Error::LockIsLink(_))));
        assert!(matches!(Lock::take(hard_path), Err(Error::LockIsLink(_))));
    }
}
