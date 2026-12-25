use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nix::sys::signal::{Signal, kill};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::Pid;
use tokio::signal::unix::{SignalKind, signal};

const RUNS: &str = "/tmp/.x100-run";

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "macos")]
    if let Some(code) = crate::watcher::main(&args) {
        return code;
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => return fail(&format!("no runtime: {e}")),
    };
    match args.first().map(String::as_str) {
        Some("tunnel") => runtime.block_on(tunnel()),
        Some("exec") => runtime.block_on(exec(&args[1..])),
        Some("run") => runtime.block_on(run(&args[1..])),
        Some("kill") => end(&args[1..]),
        Some("lock") => lock(&args[1..]),
        Some("memory") => {
            let (free, total) = crate::memory::memory();
            println!("{total} {free}");
            ExitCode::SUCCESS
        }
        _ => fail(
            "usage: x100-sandbox tunnel | exec ... | run --tag T -- CMD | kill T \
             | lock [-s] [-n] [-o] [-E CODE] FILE CMD | memory",
        ),
    }
}

struct Lock<'a> {
    shared: bool,
    wait: bool,
    taken: u8,
    file: &'a str,
    command: &'a [String],
}

fn lock_args(args: &[String]) -> Option<Lock<'_>> {
    let mut lock = Lock {
        shared: false,
        wait: true,
        taken: 1,
        file: "",
        command: &[],
    };
    let mut rest = args;
    loop {
        let (first, after) = rest.split_first()?;
        match first.as_str() {
            "-s" => lock.shared = true,
            "-n" => lock.wait = false,
            "-o" => {}
            "-E" => {
                let (code, after) = after.split_first()?;
                lock.taken = code.parse().ok()?;
                rest = after;
                continue;
            }
            _ => {
                lock.file = first;
                lock.command = after;
                break;
            }
        }
        rest = after;
    }
    (!lock.command.is_empty()).then_some(lock)
}

fn lock_file(path: &str) -> std::io::Result<std::fs::File> {
    match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path),
        opened => opened,
    }
}

fn lock(args: &[String]) -> ExitCode {
    let Some(l) = lock_args(args) else {
        return fail("lock: bad arguments");
    };
    let file = match lock_file(l.file) {
        Ok(f) => f,
        Err(e) => return fail(&format!("lock: opening {}: {e}", l.file)),
    };
    let took = match (l.shared, l.wait) {
        (true, true) => file.lock_shared(),
        (false, true) => file.lock(),
        (true, false) => file.try_lock_shared().map_err(std::io::Error::from),
        (false, false) => file.try_lock().map_err(std::io::Error::from),
    };
    match took {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return ExitCode::from(l.taken),
        Err(e) => return fail(&format!("lock: locking {}: {e}", l.file)),
    }
    let status = match std::process::Command::new(&l.command[0])
        .args(&l.command[1..])
        .status()
    {
        Ok(s) => s,
        Err(e) => return fail(&format!("lock: running {}: {e}", l.command[0])),
    };
    let code = status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(1);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

pub(crate) fn fail(message: &str) -> ExitCode {
    eprintln!("x100-sandbox: {message}");
    ExitCode::from(125)
}

async fn tunnel() -> ExitCode {
    tokio::spawn(async {
        let Ok(mut children) = signal(SignalKind::child()) else {
            return;
        };
        while children.recv().await.is_some() {
            reap_all();
        }
    });
    match crate::tunnel::inside(tokio::io::stdin(), tokio::io::stdout()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&format!("tunnel: {e}")),
    }
}

fn reap_all() -> Vec<WaitStatus> {
    let mut reaped = Vec::new();
    while let Ok(status) = waitpid(None, Some(WaitPidFlag::WNOHANG)) {
        if status == WaitStatus::StillAlive {
            break;
        }
        reaped.push(status);
    }
    reaped
}

pub(crate) struct Parsed {
    options: Vec<(String, String)>,
    pub(crate) command: Vec<String>,
}

pub(crate) fn parse(args: &[String]) -> Option<Parsed> {
    let split = args.iter().position(|a| a == "--")?;
    let (options, command) = (&args[..split], &args[split + 1..]);
    if options.len() % 2 != 0 || command.is_empty() {
        return None;
    }
    let options = options
        .chunks(2)
        .map(|p| (p[0].trim_start_matches("--").to_owned(), p[1].clone()))
        .collect();
    Some(Parsed {
        options,
        command: command.to_vec(),
    })
}

impl Parsed {
    pub(crate) fn one(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn all(&self, name: &str) -> impl Iterator<Item = (&str, &str)> {
        self.options
            .iter()
            .filter(move |(k, _)| k == name)
            .filter_map(|(_, v)| v.split_once('='))
    }
}

async fn exec(args: &[String]) -> ExitCode {
    let Some(p) = parse(args) else {
        return fail("exec: bad arguments");
    };
    let (Some(runtime), Some(name), Some(helper), Some(env_dir), Some(cwd)) = (
        p.one("runtime"),
        p.one("name"),
        p.one("helper"),
        p.one("env-dir"),
        p.one("cwd"),
    ) else {
        return fail("exec: missing an option");
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let tag = format!("{}-{nanos}", std::process::id());
    let env_file = PathBuf::from(env_dir).join(format!("{tag}.env"));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&env_file)
        .and_then(|mut f| {
            let vars = std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
            for (k, v) in vars {
                if !v.contains('\n') {
                    writeln!(f, "{k}={v}")?;
                }
            }
            Ok(())
        });
    if let Err(e) = written {
        return fail(&format!("exec: writing the environment: {e}"));
    }
    let runtime_env: Vec<(&str, &str)> = p.all("runtime-env").collect();
    let mut command = tokio::process::Command::new(runtime);
    command.env_clear().envs(runtime_env.iter().copied());
    command.arg("exec").arg("-i");
    if std::io::stdin().is_terminal() {
        command.arg("-t");
    }
    command.arg("--env-file").arg(&env_file).args(["-w", cwd]);
    for (k, v) in p.all("set") {
        command.arg("-e").arg(format!("{k}={v}"));
    }
    command
        .args([name, helper, "run", "--tag", &tag, "--"])
        .args(&p.command);
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&env_file);
            return fail(&format!("exec: starting {runtime}: {e}"));
        }
    };
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) else {
        return fail("exec: cannot handle signals");
    };
    let ended = tokio::select! {
        biased;
        _ = term.recv() => None,
        _ = int.recv() => None,
        _ = hup.recv() => None,
        s = child.wait() => s.ok(),
    };
    let status = match ended {
        Some(s) if s.signal().is_none() => s.code(),
        _ => {
            let kill = tokio::process::Command::new(runtime)
                .env_clear()
                .envs(runtime_env.iter().copied())
                .args(["exec", name, helper, "kill", &tag])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status();
            let _ = tokio::time::timeout(KILL_CARRIED, kill).await;
            match tokio::time::timeout(CLIENT_ENDS, child.wait()).await {
                Ok(Ok(s)) => s.code(),
                _ => {
                    let _ = child.kill().await;
                    None
                }
            }
        }
    };
    let _ = std::fs::remove_file(&env_file);
    ExitCode::from(status.and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

const GRACE: Duration = Duration::from_secs(3);

const ENDED: Duration = GRACE.saturating_add(Duration::from_secs(2));

const KILL_CARRIED: Duration = ENDED.saturating_add(Duration::from_secs(15));

const CLIENT_ENDS: Duration = Duration::from_secs(5);

pub(crate) const STOP_TAKES: Duration = KILL_CARRIED.saturating_add(CLIENT_ENDS);

async fn run(args: &[String]) -> ExitCode {
    let Some(p) = parse(args) else {
        return fail("run: bad arguments");
    };
    let Some(tag) = p.one("tag") else {
        return fail("run: no tag");
    };
    #[cfg(target_os = "linux")]
    if let Err(e) = nix::sys::prctl::set_child_subreaper(true) {
        return fail(&format!("run: cannot become a subreaper: {e}"));
    }
    let record = PathBuf::from(RUNS).join(tag);
    let _ = std::fs::create_dir_all(RUNS);
    if let Err(e) = std::fs::write(&record, std::process::id().to_string()) {
        return fail(&format!("run: recording the command: {e}"));
    }
    let child = match std::process::Command::new(&p.command[0])
        .args(&p.command[1..])
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&record);
            return fail(&format!("run: starting {}: {e}", p.command[0]));
        }
    };
    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap_or(i32::MAX));
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) else {
        return fail("run: cannot handle signals");
    };
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let mut deadline: Option<tokio::time::Instant> = None;
    let mut code: Option<u8> = None;
    while code.is_none() {
        tokio::select! {
            _ = tick.tick() => {}
            _ = term.recv() => deadline = deadline.or(Some(stop(pid))),
            _ = int.recv() => deadline = deadline.or(Some(stop(pid))),
            _ = hup.recv() => deadline = deadline.or(Some(stop(pid))),
        }
        for status in reap_all() {
            code = match status {
                WaitStatus::Exited(p, c) if p == pid => Some(u8::try_from(c).unwrap_or(1)),
                WaitStatus::Signaled(p, s, _) if p == pid => Some(128u8.saturating_add(s as u8)),
                _ => code,
            };
        }
        if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
            code = Some(137);
        }
    }
    kill_descendants();
    let _ = std::fs::remove_file(&record);
    ExitCode::from(code.unwrap_or(1))
}

fn stop(pid: Pid) -> tokio::time::Instant {
    let _ = kill(pid, Signal::SIGTERM);
    tokio::time::Instant::now() + GRACE
}

fn kill_descendants() {
    let me = std::process::id();
    for _ in 0..50 {
        let below = descendants(me);
        if below.is_empty() {
            return;
        }
        for pid in below {
            if let Ok(pid) = i32::try_from(pid) {
                let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
        reap_all();
    }
}

fn descendants(root: u32) -> Vec<u32> {
    let mut parent_of: HashMap<u32, u32> = HashMap::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for entry in dir.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse().ok()) else {
                continue;
            };
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            let ppid = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok());
            if let Some(ppid) = ppid {
                parent_of.insert(pid, ppid);
            }
        }
    }
    let mut found: HashSet<u32> = HashSet::new();
    let mut frontier = vec![root];
    while let Some(p) = frontier.pop() {
        for (child, parent) in &parent_of {
            if *parent == p && found.insert(*child) {
                frontier.push(*child);
            }
        }
    }
    found.into_iter().collect()
}

fn end(args: &[String]) -> ExitCode {
    let Some(tag) = args.first() else {
        return fail("kill: no tag");
    };
    if tag.contains('/') {
        return fail("kill: bad tag");
    }
    let record = PathBuf::from(RUNS).join(tag);
    let pid = std::fs::read_to_string(&record)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let Some(pid) = pid else {
        return fail("kill: no such command");
    };
    let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
    let until = std::time::Instant::now() + ENDED;
    while record.exists() {
        if std::time::Instant::now() >= until {
            return fail("kill: the command did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_slot_that_may_only_be_read_is_still_locked() {
        let dir = tempfile::tempdir().unwrap();
        let slot = dir.path().join("slot0");
        std::fs::write(&slot, "").unwrap();
        std::fs::set_permissions(&slot, std::fs::Permissions::from_mode(0o444)).unwrap();
        let slot = slot.to_str().unwrap();
        lock_file(slot).unwrap().try_lock().unwrap();
        let held = lock_file(slot).unwrap();
        held.try_lock().unwrap();
        assert!(lock_file(slot).unwrap().try_lock().is_err());
    }

    #[test]
    fn a_missing_lock_file_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("build.lock");
        lock_file(file.to_str().unwrap())
            .unwrap()
            .try_lock()
            .unwrap();
        assert!(file.exists());
    }
}
