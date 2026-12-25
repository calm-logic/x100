use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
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

const MARKS_LOST_WAITS: Duration = Duration::from_millis(20);

#[derive(Debug, Clone)]
pub(crate) struct Marks {
    dir: PathBuf,
}

struct Search {
    mark: File,
    canary: File,
    kept: Vec<Kept>,
}

struct Kept {
    path: PathBuf,
    inode: u64,
}

#[derive(Default)]
struct Paused(Vec<(i32, u64)>);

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

impl Kept {
    fn new(path: PathBuf) -> Result<Self, Error> {
        let inode = std::fs::symlink_metadata(&path)
            .map_err(io(format!("looking at {}", path.display())))?
            .ino();
        Ok(Self { path, inode })
    }

    fn is_there(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|now| now.ino() == self.inode)
    }
}

impl Paused {
    fn pause(&mut self, process: Process) {
        let Some(unique) = process.unique_id() else {
            return;
        };
        if process.signal(Signal::SIGSTOP as i32).is_ok() {
            self.0.push((process.pid(), unique));
        }
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        for (pid, unique) in &self.0 {
            let now = Process::now(*pid).filter(|p| p.unique_id() == Some(*unique));
            if let Some(process) = now {
                let _ = process.signal(Signal::SIGCONT as i32);
            }
        }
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
        let until = Instant::now() + ENDING_TAKES;
        let mut made = Vec::new();
        let ended = loop {
            let tried = self
                .bring_back(&mut made)
                .and_then(|()| self.end(&self.sandbox()));
            match tried {
                Err(Error::StillRunning(names)) => break Err(Error::StillRunning(names)),
                Err(_) if Instant::now() < until => std::thread::sleep(MARKS_LOST_WAITS),
                done => break done,
            }
        };
        self.leave_nothing(&made);
        ended
    }

    fn bring_back(&self, made: &mut Vec<PathBuf>) -> Result<(), Error> {
        let gone = self.dir.ancestors().take_while(|d| !d.exists());
        for folder in gone.map(Path::to_path_buf) {
            if !made.contains(&folder) {
                made.push(folder);
            }
        }
        if let Some(parent) = self.dir.parent() {
            std::fs::create_dir_all(parent).map_err(io(format!("making {}", parent.display())))?;
        }
        self.restore()
    }

    fn leave_nothing(&self, made: &[PathBuf]) {
        if !made.contains(&self.dir) {
            return;
        }
        let _ = std::fs::remove_file(self.sandbox());
        let _ = std::fs::remove_file(self.dir.join(CANARY));
        let mut deepest_first: Vec<&PathBuf> = made.iter().collect();
        deepest_first.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for folder in deepest_first {
            let _ = std::fs::remove_dir(folder);
        }
    }

    pub(crate) fn holds(&self, mark: &Path, pid: i32) -> Result<bool, Error> {
        let search = self.search(mark)?;
        let is_member = Process::now(pid).is_some_and(|p| search.is_member(p));
        search.could_tell()?;
        Ok(is_member)
    }

    fn search(&self, mark: &Path) -> Result<Search, Error> {
        Ok(Search {
            mark: file(mark)?,
            canary: file(&self.dir.join(CANARY))?,
            kept: vec![
                Kept::new(self.sandbox())?,
                Kept::new(self.dir.join(CANARY))?,
            ],
        })
    }

    fn end(&self, mark: &Path) -> Result<(), Error> {
        let search = self.search(mark)?;
        let until = Instant::now() + ENDING_TAKES;
        let mut last = Found::default();
        let mut paused = Paused::default();
        loop {
            let found = search.look(&HashSet::new())?;
            if found.nothing_is_left(&last) {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(Error::StillRunning(names(&found.members)));
            }
            search.hold(&found, until, &mut paused)?;
            for member in search.look(&found.others)?.members {
                let _ = member.signal(Signal::SIGKILL as i32);
            }
            last = found;
        }
    }
}

impl Search {
    fn is_member(&self, process: Process) -> bool {
        process.is_refused(&self.canary)
            && process.is_sandboxed()
            && process.may_read(&self.mark)
            && process.is_refused(&self.canary)
    }

    fn could_tell(&self) -> Result<(), Error> {
        match self.kept.iter().find(|k| !k.is_there()) {
            None => Ok(()),
            Some(gone) => Err(Error::Spec(format!(
                "{} was removed while the sandbox was ending, so its processes can't be told from others",
                gone.path.display()
            ))),
        }
    }

    fn look(&self, passed: &HashSet<i32>) -> Result<Found, Error> {
        let mine = x100_seatbelt::mine().map_err(io("listing processes"))?;
        self.look_among(mine, passed)
    }

    fn look_among(&self, pids: Vec<i32>, passed: &HashSet<i32>) -> Result<Found, Error> {
        let mut found = Found::default();
        for pid in pids {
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
        self.could_tell()?;
        Ok(found)
    }

    fn hold(&self, found: &Found, until: Instant, paused: &mut Paused) -> Result<(), Error> {
        let mut passed = found.others.clone();
        let mut members = found.members.clone();
        loop {
            for member in &members {
                paused.pause(*member);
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
    use std::io::Read;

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

    struct Reader(std::process::Child);

    impl Reader {
        fn new(profile: &str) -> (Self, Process) {
            let child = std::process::Command::new("/usr/bin/sandbox-exec")
                .args(["-p", profile, "/bin/sleep", "60"])
                .spawn()
                .unwrap();
            let pid = child.id().cast_signed();
            let reader = Self(child);
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                let process = Process::now(pid).filter(|p| p.is_sandboxed());
                if let Some(process) = process.filter(|p| p.name().as_deref() == Some("sleep")) {
                    return (reader, process);
                }
                assert!(Instant::now() < until, "the reader never started");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn is_paused(&self) -> bool {
            let out = std::process::Command::new("/bin/ps")
                .args(["-o", "state=", "-p", &self.0.id().to_string()])
                .output()
                .unwrap();
            out.stdout.starts_with(b"T")
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn once_a_mark_is_gone_no_process_is_taken_for_a_member() {
        for gone in [CANARY, SANDBOX] {
            for back in [false, true] {
                let base = tempfile::tempdir().unwrap();
                let marks = Marks::at(base.path().canonicalize().unwrap().join("marks"));
                marks.restore().unwrap();
                let (_reader, process) = Reader::new("(version 1)(allow default)");
                let look =
                    |search: &Search| search.look_among(vec![process.pid()], &HashSet::new());
                let search = marks.search(&marks.sandbox()).unwrap();
                assert!(look(&search).unwrap().members.is_empty());
                std::fs::remove_file(marks.dir().join(gone)).unwrap();
                if back {
                    marks.restore().unwrap();
                }
                assert!(look(&search).is_err(), "{gone}, made again: {back}");
            }
        }
    }

    #[test]
    fn a_process_that_was_paused_and_not_ended_goes_on() {
        let (reader, process) = Reader::new("(version 1)(allow default)");
        let mut paused = Paused::default();
        paused.pause(process);
        assert!(reader.is_paused());
        drop(paused);
        assert!(!reader.is_paused());
    }

    #[test]
    fn a_paused_process_that_became_another_program_goes_on() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "echo up; read go; exec /bin/sleep 60"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut go = child.stdin.take().unwrap();
        let mut up = [0u8; 3];
        child.stdout.take().unwrap().read_exact(&mut up).unwrap();
        let reader = Reader(child);
        let pid = reader.0.id().cast_signed();
        let before = Process::now(pid).unwrap();
        let mut paused = Paused::default();
        paused.pause(before);
        before.signal(Signal::SIGCONT as i32).unwrap();
        go.write_all(b"go\n").unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let after = loop {
            match Process::now(pid) {
                Some(now) if now.name().as_deref() == Some("sleep") => break now,
                _ => assert!(Instant::now() < until, "it never became sleep"),
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_ne!(before, after);
        after.signal(Signal::SIGSTOP as i32).unwrap();
        assert!(reader.is_paused());
        drop(paused);
        assert!(!reader.is_paused());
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
