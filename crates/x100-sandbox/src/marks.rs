use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::fcntl::OFlag;
use nix::sys::signal::Signal;
use nix::sys::stat::Mode;
use x100_seatbelt::{File, Process};

use crate::{Error, io};

const SANDBOX: &str = "sandbox";
const CANARY: &str = "canary";
const GATE: &str = "gate";

const ENDING_TAKES: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub(crate) struct Marks {
    dir: PathBuf,
}

struct Search {
    mark: File,
    canary: File,
}

#[derive(Debug, Default)]
struct Found {
    members: Vec<Process>,
    vanished: HashSet<i32>,
    others: HashSet<i32>,
}

impl Found {
    fn nothing_is_left(&self, last: &Found) -> bool {
        let known = |pid| last.others.contains(pid) || last.vanished.contains(pid);
        self.members.is_empty() && self.vanished.iter().all(known)
    }
}

impl Marks {
    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(crate) fn make(&self) -> Result<(), Error> {
        self.restore()?;
        let gate = self.gate();
        nix::unistd::mkfifo(&gate, Mode::S_IRUSR | Mode::S_IWUSR)
            .map_err(|e| io(format!("making {}", gate.display()))(e.into()))
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn sandbox(&self) -> PathBuf {
        self.dir.join(SANDBOX)
    }

    pub(crate) fn gate(&self) -> PathBuf {
        self.dir.join(GATE)
    }

    pub(crate) fn command(&self, name: &str) -> Result<PathBuf, Error> {
        let plain = name.bytes().all(|b| b.is_ascii_alphanumeric()) && !name.is_empty();
        if !plain || [SANDBOX, CANARY, GATE].contains(&name) {
            return Err(Error::Spec(format!("{name:?} cannot name a command")));
        }
        Ok(self.dir.join(name))
    }

    fn restore(&self) -> Result<(), Error> {
        match std::fs::create_dir(&self.dir) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => {
                return Err(io(format!("making {}", self.dir.display()))(e));
            }
            _ => {}
        }
        touch(&self.sandbox())?;
        touch(&self.dir.join(CANARY))
    }

    pub(crate) fn enter(&self, name: &str) -> Result<PathBuf, Error> {
        let mark = self.command(name)?;
        let gate = self.gate();
        let closed = |e: std::io::Error| {
            let unwatched = e.raw_os_error() == Some(Errno::ENXIO as i32);
            if unwatched || e.kind() == ErrorKind::NotFound {
                return Error::Spec("this sandbox has ended".into());
            }
            io(format!("opening {}", gate.display()))(e)
        };
        let mut watcher = OpenOptions::new()
            .write(true)
            .custom_flags(OFlag::O_NONBLOCK.bits())
            .open(&gate)
            .map_err(closed)?;
        let is_gate = watcher.metadata().is_ok_and(|m| m.file_type().is_fifo());
        if !is_gate {
            return Err(Error::Spec(format!("{} is not a gate", gate.display())));
        }
        touch(&mark)?;
        let me = std::process::id();
        let unique = x100_seatbelt::unique_id(me.cast_signed())
            .ok_or_else(|| Error::Spec("this process has no identity".into()))?;
        watcher
            .write_all(format!("{name} {me} {unique}\n").as_bytes())
            .map_err(io("telling the sandbox's watcher of a command"))?;
        Ok(mark)
    }

    pub(crate) fn close(&self) -> Result<(), Error> {
        let gate = self.gate();
        match std::fs::remove_file(&gate) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(io(format!("closing {}", gate.display()))(e))
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn end_command(&self, name: &str) -> Result<(), Error> {
        let mark = self.command(name)?;
        self.restore()?;
        touch(&mark)?;
        self.end(&mark)?;
        let _ = std::fs::remove_file(&mark);
        Ok(())
    }

    pub(crate) fn end_all(&self) -> Result<(), Error> {
        self.close()?;
        self.restore()?;
        self.end(&self.sandbox())
    }

    pub(crate) fn holds(&self, mark: &Path, pid: i32) -> Result<bool, Error> {
        let search = self.search(mark)?;
        Ok(Process::now(pid).is_some_and(|p| search.is_member(p)))
    }

    fn search(&self, mark: &Path) -> Result<Search, Error> {
        Ok(Search {
            mark: file(mark)?,
            canary: file(&self.dir.join(CANARY))?,
        })
    }

    fn end(&self, mark: &Path) -> Result<(), Error> {
        let search = self.search(mark)?;
        let until = Instant::now() + ENDING_TAKES;
        let mut last = Found::default();
        loop {
            let found = search.look(&HashSet::new())?;
            if found.nothing_is_left(&last) {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(Error::StillRunning(names(&found.members)));
            }
            search.hold(&found, until)?;
            for member in search.look(&found.others)?.members {
                let _ = member.signal(Signal::SIGKILL as i32);
            }
            last = found;
        }
    }
}

impl Search {
    fn is_member(&self, process: Process) -> bool {
        process.is_sandboxed() && process.may_read(&self.mark) && !process.may_read(&self.canary)
    }

    fn look(&self, passed: &HashSet<i32>) -> Result<Found, Error> {
        let mut found = Found::default();
        for pid in x100_seatbelt::mine().map_err(io("listing processes"))? {
            if passed.contains(&pid) {
                continue;
            }
            match Process::now(pid) {
                Some(p) if self.is_member(p) => found.members.push(p),
                Some(p) if p.is_current() => {
                    found.others.insert(pid);
                }
                _ => {
                    found.vanished.insert(pid);
                }
            }
        }
        Ok(found)
    }

    fn hold(&self, found: &Found, until: Instant) -> Result<(), Error> {
        let mut passed = found.others.clone();
        let mut members = found.members.clone();
        loop {
            for member in &members {
                let _ = member.signal(Signal::SIGSTOP as i32);
                passed.insert(member.pid());
            }
            let new = self.look(&passed)?;
            let quiet = new.members.is_empty() && new.vanished.is_empty();
            if quiet || Instant::now() >= until {
                return Ok(());
            }
            passed.extend(new.others);
            passed.extend(new.vanished);
            members = new.members;
        }
    }
}

fn touch(path: &Path) -> Result<(), Error> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map(drop)
        .map_err(io(format!("making {}", path.display())))
}

fn file(path: &Path) -> Result<File, Error> {
    File::new(path).map_err(io(format!("naming {}", path.display())))
}

fn names(members: &[Process]) -> String {
    if members.is_empty() {
        return "processes kept starting and ending too fast to tell whose they were".into();
    }
    let names: Vec<String> = members
        .iter()
        .map(|p| format!("{} {}", p.pid(), p.name().unwrap_or_default()))
        .collect();
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(vanished: &[i32], others: &[i32]) -> Found {
        Found {
            members: Vec::new(),
            vanished: vanished.iter().copied().collect(),
            others: others.iter().copied().collect(),
        }
    }

    #[test]
    fn a_process_that_vanished_before_it_was_told_apart_may_have_left_a_child() {
        assert!(found(&[], &[1]).nothing_is_left(&found(&[], &[])));
        assert!(!found(&[7], &[1]).nothing_is_left(&found(&[], &[1])));
        assert!(!found(&[7, 8], &[1]).nothing_is_left(&found(&[7], &[1])));
        assert!(found(&[7], &[1]).nothing_is_left(&found(&[7], &[1])));
        assert!(found(&[7], &[1]).nothing_is_left(&found(&[], &[1, 7])));
    }

    #[test]
    fn a_member_is_left_whatever_else_is_known() {
        let me = Process::now(std::process::id().cast_signed()).unwrap();
        let with_a_member = Found {
            members: vec![me],
            ..Found::default()
        };
        assert!(!with_a_member.nothing_is_left(&found(&[], &[me.pid()])));
    }

    #[test]
    fn a_command_is_not_named_after_a_mark_or_a_path() {
        let marks = Marks::at(PathBuf::from("/marks"));
        assert_eq!(marks.command("p1").unwrap(), Path::new("/marks/p1"));
        for name in ["", "sandbox", "canary", "gate", "..", "a/b", "a b"] {
            assert!(marks.command(name).is_err(), "{name:?}");
        }
    }
}
