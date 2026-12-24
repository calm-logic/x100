#![deny(unsafe_code)]
#![cfg(target_os = "macos")]

#[allow(unsafe_code)]
mod kernel;

use std::ffi::CString;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use kernel::Verdict;

pub const PORT_LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/x100-ports.dylib"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Process {
    pid: i32,
    version: i32,
}

#[derive(Debug, Clone)]
pub struct File {
    path: PathBuf,
    name: CString,
}

impl File {
    pub fn new(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            name: CString::new(path.as_os_str().as_bytes())?,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn mine() -> io::Result<Vec<i32>> {
    kernel::pids()
}

pub fn unique_id(pid: i32) -> Option<u64> {
    kernel::identity(pid).map(|i| i.unique)
}

pub fn leave_system_ports() -> io::Result<()> {
    kernel::leave_system_ports()
}

pub fn leave_terminal() -> io::Result<()> {
    match std::fs::File::open("/dev/tty") {
        Ok(terminal) => kernel::leave_terminal(terminal.as_fd()),
        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => Ok(()),
        Err(e) => Err(e),
    }
}

impl Process {
    pub fn now(pid: i32) -> Option<Self> {
        let version = kernel::identity(pid)?.version;
        Some(Self { pid, version })
    }

    pub fn pid(self) -> i32 {
        self.pid
    }

    pub fn is_current(self) -> bool {
        Self::now(self.pid) == Some(self)
    }

    pub fn is_sandboxed(self) -> bool {
        kernel::verdict(self.pid, self.version, None) == Verdict::Refused
    }

    pub fn may_read(self, file: &File) -> bool {
        kernel::verdict(self.pid, self.version, Some(&file.name)) == Verdict::Allowed
    }

    pub fn is_refused(self, file: &File) -> bool {
        kernel::verdict(self.pid, self.version, Some(&file.name)) == Verdict::Refused
    }

    pub fn unique_id(self) -> Option<u64> {
        unique_id(self.pid)
    }

    pub fn name(self) -> Option<String> {
        let name = kernel::name(self.pid)?;
        self.is_current().then_some(name)
    }

    pub fn signal(self, signal: i32) -> io::Result<()> {
        kernel::signal(self.pid, self.version, signal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Child(std::process::Child);

    impl Child {
        fn start() -> Self {
            Self(
                std::process::Command::new("/bin/sleep")
                    .arg("60")
                    .spawn()
                    .unwrap(),
            )
        }

        fn pid(&self) -> i32 {
            self.0.id() as i32
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn running(pid: i32) -> Process {
        loop {
            let process = Process::now(pid).unwrap();
            if process.name().as_deref() == Some("sleep") {
                return process;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_signal_reaches_the_process_it_names_and_no_other_version_of_its_pid() {
        let mut child = Child::start();
        let process = running(child.pid());
        let another = Process {
            version: process.version + 1,
            ..process
        };
        assert_eq!(
            another.signal(libc::SIGTERM).unwrap_err().raw_os_error(),
            Some(libc::ESRCH)
        );
        assert!(!another.is_current());
        process.signal(libc::SIGKILL).unwrap();
        let status = child.0.wait().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGKILL)
        );
    }

    #[test]
    fn this_users_processes_are_listed_and_an_ended_one_has_no_identity() {
        let child = Child::start();
        let pid = child.pid();
        assert!(mine().unwrap().contains(&pid));
        assert!(mine().unwrap().contains(&(std::process::id() as i32)));
        let unique = unique_id(pid).unwrap();
        running(pid);
        assert_eq!(unique_id(pid), Some(unique));
        drop(child);
        assert_eq!(Process::now(pid), None);
    }

    #[test]
    fn a_process_in_no_sandbox_may_read_and_a_stale_one_may_not() {
        let me = Process::now(std::process::id() as i32).unwrap();
        let file = File::new(Path::new("/usr/bin/true")).unwrap();
        assert!(!me.is_sandboxed());
        assert!(me.may_read(&file));
        let stale = Process {
            version: me.version + 1,
            ..me
        };
        assert!(stale.is_sandboxed());
        assert!(!stale.may_read(&file));
    }
}
