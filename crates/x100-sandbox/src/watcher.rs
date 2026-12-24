use std::ffi::OsString;
use std::io::{ErrorKind, IsTerminal, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use nix::errno::Errno;
use nix::fcntl::OFlag;
use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};

use crate::browser;
use crate::helper::{Parsed, fail, parse};
use crate::marks::Marks;
use crate::seatbelt::SANDBOX_EXEC;
use crate::{Error, io};

pub(crate) const READY: &str = "ready";

const LINGERS: Duration = Duration::from_secs(60);

pub(crate) fn main(args: &[String]) -> Option<ExitCode> {
    match args.first().map(String::as_str)? {
        "confine" => Some(match parse(&args[1..]) {
            Some(p) => confine(&p, p.command.clone(), Line::Dropped),
            None => fail("confine: bad arguments"),
        }),
        "browse" => Some(browser::browse(&args[1..])),
        "browsers" => Some(match parse(&args[1..]) {
            Some(p) => match p.one("socket") {
                Some(socket) => browser::serve(socket, &args[1..]),
                None => fail("browsers: missing an option"),
            },
            None => fail("browsers: bad arguments"),
        }),
        "become-browser" => Some(become_browser(&args[1..])),
        "watch" => Some(match args.get(1) {
            Some(dir) => watch(Marks::at(PathBuf::from(dir))),
            None => fail("usage: watch DIR"),
        }),
        "linger" => Some(linger()),
        "lingering" => Some(lingering()),
        _ => None,
    }
}

fn become_browser(args: &[String]) -> ExitCode {
    let Some(p) = parse(args) else {
        return fail("become-browser: bad arguments");
    };
    let (program, args) = match browser::take_pipes() {
        Ok(taken) => taken,
        Err(why) => return fail(&why),
    };
    let command = [p.command.clone(), vec![program], args].concat();
    confine(&p, command, Line::Kept)
}

#[derive(PartialEq, Eq)]
enum Line {
    Kept,
    Dropped,
}

fn confine(p: &Parsed, command: Vec<String>, launchd: Line) -> ExitCode {
    let (Some(marks), Some(profile)) = (p.one("marks"), p.one("profile")) else {
        return fail("confine: missing an option");
    };
    let own = match p.one("name") {
        Some(name) => name.to_owned(),
        None => format!("c{}", std::process::id()),
    };
    let mark = match Marks::at(PathBuf::from(marks)).enter(&own) {
        Ok(mark) => mark,
        Err(e) => return fail(&e.to_string()),
    };
    if launchd == Line::Dropped
        && let Err(e) = x100_seatbelt::leave_system_ports()
    {
        return fail(&format!("letting go of the system's ports: {e}"));
    }
    if !std::io::stdin().is_terminal()
        && let Err(e) = x100_seatbelt::leave_terminal()
    {
        return fail(&format!("letting go of the daemon's terminal: {e}"));
    }
    let mut named = OsString::from("MARK=");
    named.push(mark);
    let failed = std::process::Command::new(SANDBOX_EXEC)
        .args(["-f", profile, "-D"])
        .arg(named)
        .args(command)
        .exec();
    fail(&format!("starting {SANDBOX_EXEC}: {failed}"))
}

fn watch(marks: Marks) -> ExitCode {
    let watched = watch_until_let_go(&marks);
    let ended = marks.end_all();
    match watched.and(ended) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&format!("watch: {e}")),
    }
}

fn reading(fd: &impl AsRawFd) -> KEvent {
    KEvent::new(
        fd.as_raw_fd().cast_unsigned() as usize,
        EventFilter::EVFILT_READ,
        EventFlag::EV_ADD,
        FilterFlag::empty(),
        0,
        0,
    )
}

pub(crate) fn exiting(pid: i32) -> KEvent {
    KEvent::new(
        pid.cast_unsigned() as usize,
        EventFilter::EVFILT_PROC,
        EventFlag::EV_ADD | EventFlag::EV_ONESHOT,
        FilterFlag::NOTE_EXIT,
        0,
        0,
    )
}

fn watch_until_let_go(marks: &Marks) -> Result<(), Error> {
    let watching = |e: Errno| io("watching the sandbox")(e.into());
    let queue = Kqueue::new().map_err(watching)?;
    let gate = marks.gate();
    let mut commands = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(OFlag::O_NONBLOCK.bits())
        .open(&gate)
        .map_err(io(format!("opening {}", gate.display())))?;
    let stdin = std::io::stdin();
    let daemon = nix::unistd::getppid().as_raw();
    queue
        .kevent(
            &[reading(&stdin.as_fd()), reading(&commands), exiting(daemon)],
            &mut [],
            None,
        )
        .map_err(watching)?;
    println!("{READY}");

    let mut running: Vec<(i32, String)> = Vec::new();
    let mut heard = Vec::new();
    loop {
        let mut events = [exiting(0); 32];
        let count = match queue.kevent(&[], &mut events, None) {
            Ok(n) => n,
            Err(Errno::EINTR) => continue,
            Err(e) => return Err(watching(e)),
        };
        for event in &events[..count] {
            let from = i32::try_from(event.ident()).unwrap_or(-1);
            if event.filter() == Ok(EventFilter::EVFILT_PROC) {
                if from == daemon {
                    return Ok(());
                }
                for (_, name) in running.extract_if(.., |(pid, _)| *pid == from) {
                    end(marks, name);
                }
            } else if from == stdin.as_raw_fd() {
                return Ok(());
            } else {
                hear(&mut commands, &mut heard)?;
            }
        }
        while let Some(line) = next_line(&mut heard) {
            let Some((name, pid, unique)) = command(&line) else {
                continue;
            };
            let watched = queue.kevent(&[exiting(pid)], &mut [], None).is_ok();
            if watched && x100_seatbelt::unique_id(pid) == Some(unique) {
                running.push((pid, name));
            } else {
                end(marks, name);
            }
        }
    }
}

fn hear(commands: &mut std::fs::File, heard: &mut Vec<u8>) -> Result<(), Error> {
    let mut some = [0u8; 4096];
    loop {
        match commands.read(&mut some) {
            Ok(0) => return Ok(()),
            Ok(n) => heard.extend_from_slice(&some[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(io("hearing of a command")(e)),
        }
    }
}

fn next_line(heard: &mut Vec<u8>) -> Option<String> {
    let end = heard.iter().position(|b| *b == b'\n')?;
    let line: Vec<u8> = heard.drain(..=end).collect();
    Some(String::from_utf8_lossy(&line[..end]).into_owned())
}

fn command(line: &str) -> Option<(String, i32, u64)> {
    let mut words = line.split(' ');
    let name = words.next()?.to_owned();
    Some((
        name,
        words.next()?.parse().ok()?,
        words.next()?.parse().ok()?,
    ))
}

fn end(marks: &Marks, name: String) {
    let marks = marks.clone();
    std::thread::spawn(move || {
        if let Err(e) = marks.end_command(&name) {
            eprintln!("x100-sandbox: ending what {name} left: {e}");
        }
    });
}

fn linger() -> ExitCode {
    let child = std::env::current_exe().and_then(|me| {
        std::process::Command::new(me)
            .arg("lingering")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
    });
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return fail(&format!("linger: {e}")),
    };
    let mut detached = [0u8; 1];
    let told = child
        .stdout
        .take()
        .is_some_and(|mut out| out.read_exact(&mut detached).is_ok());
    if !told {
        return fail("linger: the child did not detach");
    }
    println!("{}", child.id());
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    ExitCode::SUCCESS
}

fn lingering() -> ExitCode {
    if let Err(e) = nix::unistd::setsid() {
        return fail(&format!("lingering: {e}"));
    }
    if std::io::stdout().write_all(b"\n").is_err() || std::io::stdout().flush().is_err() {
        return fail("lingering: nobody listens");
    }
    std::thread::sleep(LINGERS);
    ExitCode::SUCCESS
}
