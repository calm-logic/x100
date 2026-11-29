//! Opening a SQLite file the way every store here wants it.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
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

pub(crate) fn connect(path: &Path, durability: Durability) -> Result<Connection> {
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

/// An exclusive claim on a store, released when the process ends however it ends. A killed process
/// cannot leave it behind, which a lock file's mere existence would.
///
/// On Unix it is a POSIX record lock (`fcntl` `F_SETLK` on the whole file), which belongs to the
/// process and is not inherited by a child it forks. A `flock` belongs to the open file instead,
/// which every child shares from its fork until its exec closes it: a daemon killed while a child
/// was between the two left the lock held by that child, and the daemon started after it was
/// refused as one already running. A record lock has two catches, both kept from biting here. A
/// second take in the same process would succeed, so [`HELD`] refuses it. And closing any
/// descriptor of the file releases the process's lock, so nothing but the lock opens it, a second
/// take is refused before it opens the file, and a lock is forgotten in [`HELD`] only after its
/// descriptor is closed.
pub(crate) struct Lock {
    file: Option<File>,
    key: PathBuf,
}

/// The lock files this process holds, by their canonical path.
static HELD: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

impl Lock {
    pub(crate) fn take(path: PathBuf) -> Result<Lock> {
        let key = canonical(&path)?;
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        if held.contains(&key) {
            return Err(Error::Locked(path));
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        match exclusive(&file) {
            Ok(true) => {
                held.insert(key.clone());
                Ok(Lock {
                    file: Some(file),
                    key,
                })
            }
            Ok(false) => Err(Error::Locked(path)),
            Err(source) => Err(Error::Io { path, source }),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closed first: forgotten first, another take in this process could lock the file and
        // have this close release its lock.
        drop(self.file.take());
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
    }
}

/// `path` with its directory resolved, so two names of one lock file are one key. The file itself
/// may not exist yet.
fn canonical(path: &Path) -> Result<PathBuf> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let name = path.file_name().ok_or_else(|| Error::Io {
        path: path.to_owned(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"),
    })?;
    Ok(std::fs::canonicalize(dir).map_err(io(dir))?.join(name))
}

/// Takes the whole of `file` for this process without waiting: `Ok(false)` when another holds it.
#[cfg(unix)]
fn exclusive(file: &File) -> std::io::Result<bool> {
    use rustix::fs::{FlockOperation, fcntl_lock};
    match fcntl_lock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(true),
        Err(e) if e == rustix::io::Errno::AGAIN || e == rustix::io::Errno::ACCESS => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Elsewhere no process forks, so the open file's own lock serves.
#[cfg(not(unix))]
fn exclusive(file: &File) -> std::io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(all(test, unix))]
mod tests {
    //! A daemon killed while a child it started shares its lock's open file must leave nothing a
    //! new daemon is refused by. A child shares it from its fork until its exec closes the copy,
    //! which is when the killed daemon's lock was found held (tsk_01M8JS87NVKCSQC259NCC6M0H4).
    //! Holding a child in that window takes a `pre_exec` hook, which is `unsafe`, and the
    //! workspace forbids that; so the child here keeps its copy of the open file past its exec,
    //! as its stdout, and waits on a FIFO beside the lock until the test opens and closes it.
    //! Nothing depends on timing. The daemon is this test binary run again with `HELPER` set.

    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use super::Lock;
    use crate::error::Error;

    const HELPER: &str = "X100_DB_LOCK_TEST";
    const NAME: &str =
        "db::tests::a_lock_left_only_with_a_child_of_a_killed_daemon_does_not_block_a_new_one";
    const READY: &str = "x100-db-lock-test: the child holds the lock's open file";

    /// As the daemon: takes the lock, starts a child holding a copy of its open file, says so,
    /// and holds still until it is killed.
    fn daemon(path: PathBuf) -> ! {
        let fifo = path.with_extension("fifo");
        let lock = Lock::take(path).expect("the daemon takes the lock");
        let shared = lock.file.as_ref().unwrap().try_clone().unwrap();
        // `read` ends when the test has opened the FIFO and closed it. The command is kept:
        // dropping it would close the daemon's copy of `shared`, and closing any descriptor of
        // the file lets go of a record lock, which no daemon does.
        let mut sh = Command::new("sh");
        sh.args(["-c", "read line < \"$0\" || true"])
            .arg(&fifo)
            .stdin(Stdio::null())
            .stdout(Stdio::from(shared));
        let mut child = sh.spawn().expect("sh starts");
        std::thread::spawn(move || child.wait());
        println!("\n{READY}");
        loop {
            std::thread::park();
        }
    }

    /// The daemon, killed if the test ends before it does.
    struct Killed(std::process::Child);

    impl Drop for Killed {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_lock_left_only_with_a_child_of_a_killed_daemon_does_not_block_a_new_one() {
        if let Some(path) = std::env::var_os(HELPER) {
            daemon(path.into());
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.lock");
        let fifo = path.with_extension("fifo");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let mut daemon = Killed(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .env(HELPER, &path)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut out = BufReader::new(daemon.0.stdout.take().unwrap());
        let mut line = String::new();
        while line.trim() != READY {
            line.clear();
            assert!(out.read_line(&mut line).unwrap() > 0, "the daemon ended");
        }
        assert!(
            matches!(Lock::take(path.clone()), Err(Error::Locked(_))),
            "while the daemon lives its lock holds"
        );

        // Only the pid this test made is killed; its child lives on, holding the copy.
        daemon.0.kill().unwrap();
        daemon.0.wait().unwrap();
        let after = Lock::take(path.clone());
        // The child's `read` ends once the FIFO is opened and closed, and the child with it.
        drop(std::fs::OpenOptions::new().write(true).open(&fifo).unwrap());
        assert!(
            after.is_ok(),
            "a new daemon is refused while the killed one's child holds its open file: {:?}",
            after.err()
        );
    }
}
