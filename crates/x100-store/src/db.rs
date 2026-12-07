use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{Error, Result, io};

const SCHEMA: i64 = 2;

#[derive(Clone, Copy)]
pub(crate) enum Durability {
    Full,
    Normal,
}

pub(crate) fn connect(path: &std::path::Path, durability: Durability) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    }
    let sync = match durability {
        Durability::Full => "FULL",
        Durability::Normal => "NORMAL",
    };
    conn.execute_batch(&format!("PRAGMA synchronous = {sync};"))?;
    Ok(conn)
}

pub(crate) fn connect_readonly(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(10))?;
    Ok(conn)
}

pub(crate) fn migrate(conn: &Connection, table: &str, schema: &str) -> Result<()> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA {
        return Err(Error::NewerSchema(found));
    }
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get(0),
    )?;
    if !exists {
        conn.execute_batch(schema)?;
    }
    if found < SCHEMA {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA};"))?;
    }
    Ok(())
}

static HELD: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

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
        {
            let meta = file.metadata().map_err(io(&path))?;
            if meta.nlink() > 1 {
                return Err(Error::LockIsLink(path));
            }
        }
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
