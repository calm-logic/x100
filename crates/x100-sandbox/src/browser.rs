use std::collections::HashSet;
use std::io::{ErrorKind, IoSlice, IoSliceMut, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};

use nix::errno::Errno;
use nix::fcntl::{FcntlArg, fcntl};
use nix::sys::event::Kqueue;
use nix::sys::signal::{SigSet, Signal, killpg};
use nix::sys::socket::{ControlMessage, ControlMessageOwned, MsgFlags, recvmsg, sendmsg};
use nix::sys::stat::{SFlag, fstat};
use nix::unistd::Pid;

use crate::helper::fail;
use crate::marks::Marks;
use crate::seatbelt::{CLOSED, Net, Profile, Rules, SEARCH_PATH, ancestors, existing, real};
use crate::watcher::{READY, exiting};
use crate::{Error, Layout, SandboxSpec, Source, io};

const HEADLESS: &str = "chromium_headless_shell-";
const FULL: &str = "chromium-";

const SOCKET_NAME_LIMIT: usize = 103;

const ABOVE_PIPES: RawFd = 16;
const TAKEN: u8 = 0;
const LONGEST_LINE: usize = 1 << 20;

const OWN_NAMES: &str = r#"(allow mach-register mach-lookup
  (global-name-prefix "org.chromium.Chromium.MachPortRendezvousServer."))
"#;

const LIBRARIES: &[&str] = &["/usr/lib", "/System"];

const SYSTEM_READ: &[&str] = &[
    "/usr/lib",
    "/usr/share",
    "/System",
    "/Library/Fonts",
    "/private/var/db/timezone",
    "/private/var/db/dyld",
];

const DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

const REFUSED: &[&str] = &[
    "browser-subprocess-path",
    "gpu-launcher",
    "load-and-launch-app",
    "ppapi-flash-path",
    "register-pepper-plugins",
    "renderer-cmd-prefix",
    "utility-cmd-prefix",
];

pub(crate) struct Browsers {
    shown: PathBuf,
    server: Mutex<Option<(Child, ChildStdin)>>,
}

pub(crate) struct Place<'a> {
    pub installed: &'a Path,
    pub own: &'a Path,
    pub helper: &'a Path,
    pub marks: &'a Marks,
    pub net: &'a Net<'a>,
}

impl Browsers {
    pub(crate) fn open(
        place: &Place,
        spec: &SandboxSpec,
        layout: &Layout,
    ) -> Result<Browsers, Error> {
        let socket = socket_in(&spec.dir);
        if socket.as_os_str().len() > SOCKET_NAME_LIMIT {
            return Err(Error::Spec(format!(
                "{} is too long a name for the browser's socket: keep x100's data in a shorter \
                 path",
                socket.display()
            )));
        }
        let shown = shown_in(place.own);
        let programs = show(place.installed, &shown, place.helper, &socket)?;
        let made = profile(spec, layout, place.marks, place.net, &programs);
        let file = place.own.join("browser.sb");
        std::fs::write(&file, &made.text).map_err(io(format!("writing {}", file.display())))?;
        let tmp = real(&layout.tmp);
        let mut server = Command::new(place.helper)
            .arg("browsers")
            .arg("--socket")
            .arg(&socket)
            .arg("--marks")
            .arg(place.marks.dir())
            .arg("--profile")
            .arg(&file)
            .arg("--")
            .args(made.defined())
            .env_clear()
            .env("PATH", SEARCH_PATH)
            .env("HOME", &tmp)
            .env("TMPDIR", &tmp)
            .env("LANG", "en_US.UTF-8")
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(io("starting the sandbox's browser server"))?;
        let (Some(held), Some(mut says)) = (server.stdin.take(), server.stdout.take()) else {
            return Err(Error::Spec("the browser server has no pipes".into()));
        };
        let mut said = vec![0; READY.len()];
        if says.read_exact(&mut said).is_err() || said != READY.as_bytes() {
            let _ = server.wait();
            return Err(Error::Spec("the browser server did not start".into()));
        }
        Ok(Browsers {
            shown,
            server: Mutex::new(Some((server, held))),
        })
    }

    pub(crate) fn shown(&self) -> &Path {
        &self.shown
    }

    fn let_server_go(&self) -> Option<Child> {
        let server = self.server.lock().unwrap_or_else(|e| e.into_inner()).take();
        server.map(|(server, _held)| server)
    }

    pub(crate) fn close(&self) {
        if let Some(mut server) = self.let_server_go() {
            let _ = server.wait();
        }
    }

    pub(crate) fn let_go(&self) {
        if let Some(mut server) = self.let_server_go() {
            std::thread::spawn(move || server.wait());
        }
    }
}

impl Drop for Browsers {
    fn drop(&mut self) {
        self.let_go();
    }
}

pub(crate) fn socket_in(sandbox: &Path) -> PathBuf {
    real(sandbox).join("b")
}

fn shown_in(own: &Path) -> PathBuf {
    own.join("browsers")
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let reading = || format!("reading {}", dir.display());
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io(reading()))? {
        found.push(entry.map_err(io(reading()))?.path());
    }
    found.sort();
    Ok(found)
}

fn show(
    installed: &Path,
    shown: &Path,
    helper: &Path,
    socket: &Path,
) -> Result<Vec<PathBuf>, Error> {
    let making = |p: &Path| io(format!("making {}", p.display()));
    match std::fs::remove_dir_all(shown) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(making(shown)(e)),
        _ => {}
    }
    std::fs::create_dir_all(shown).map_err(making(shown))?;
    let mut programs = Vec::new();
    for from in entries(installed)? {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let headless = name.starts_with(HEADLESS);
        if !headless && !name.starts_with(FULL) {
            let to = shown.join(&*name);
            symlink(&from, &to).map_err(making(&to))?;
            continue;
        }
        for inside in entries(&from)? {
            let to = |p: &Path| shown.join(p.strip_prefix(installed).unwrap_or(p));
            if !inside.is_dir() {
                std::fs::create_dir_all(to(&from)).map_err(making(&to(&from)))?;
                std::fs::write(to(&inside), "").map_err(making(&to(&inside)))?;
                continue;
            }
            for program in programs_in(&inside)? {
                let at = to(&program);
                let script = if headless {
                    stand_in(helper, socket, &real(&program))
                } else {
                    NO_WINDOW.to_owned()
                };
                std::fs::create_dir_all(at.parent().unwrap_or(shown)).map_err(making(&at))?;
                std::fs::write(&at, script).map_err(making(&at))?;
                std::fs::set_permissions(&at, PermissionsExt::from_mode(0o755))
                    .map_err(making(&at))?;
                if headless {
                    programs.push(real(&program));
                }
            }
        }
    }
    Ok(programs)
}

const NO_WINDOW: &str = "#!/bin/sh
echo 'x100: only the headless Chromium runs in a sandbox on macOS. Launch it with headless: true \
and no channel.' >&2
exit 1
";

fn programs_in(build: &Path) -> Result<Vec<PathBuf>, Error> {
    let plain = build.join("chrome-headless-shell");
    if plain.is_file() {
        return Ok(vec![plain]);
    }
    let mut found = Vec::new();
    for app in entries(build)? {
        let programs = app.join("Contents/MacOS");
        if programs.is_dir() {
            found.extend(entries(&programs)?);
        }
    }
    Ok(found)
}

fn stand_in(helper: &Path, socket: &Path, program: &Path) -> String {
    let quoted = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
    format!(
        "#!/bin/sh\nexec {} browse {} {} \"$@\"\n",
        quoted(helper),
        quoted(socket),
        quoted(program)
    )
}

fn profile(
    spec: &SandboxSpec,
    layout: &Layout,
    marks: &Marks,
    net: &Net,
    programs: &[PathBuf],
) -> Profile {
    let mut r = Rules::default();
    r.text.push_str(
        "(version 1)\n(deny default)\n(import \"system.sb\")\n\
         (allow process-fork)\n(deny process-exec*)\n(deny file-map-executable)\n\
         (allow signal (target same-sandbox))\n",
    );
    r.text.push_str(CLOSED);
    r.text.push_str(OWN_NAMES);
    let bundles: Vec<PathBuf> = programs
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    let work = [real(&spec.worktree)];
    let tmp = [real(&layout.tmp)];
    let hidden: Vec<PathBuf> = spec
        .paths
        .iter()
        .filter(|m| m.source == Source::Nothing)
        .map(|m| real(&m.path))
        .collect();
    let system = existing(SYSTEM_READ);
    let devices = existing(DEVICES);
    let named = bundles.iter().chain(&work).chain(&tmp).chain(&system);
    r.rule("allow", "process-exec*", "(literal {})", programs);
    r.rule(
        "allow",
        "file-map-executable",
        "(subpath {})",
        &[existing(LIBRARIES), bundles.clone()].concat(),
    );
    r.rule(
        "allow",
        "file-read-metadata",
        "(literal {})",
        &ancestors(named),
    );
    r.rule("allow", "file-read*", "(subpath {})", &system);
    r.rule("allow", "file-read*", "(subpath {})", &bundles);
    r.rule("allow", "file-read*", "(literal {})", &devices);
    r.rule(
        "allow",
        "file-write-data",
        "(literal {})",
        &existing(&["/dev/null"]),
    );
    r.rule("allow", "file-read*", "(subpath {})", &work);
    r.rule("deny", "file-read*", "(subpath {})", &hidden);
    r.rule("allow", "file-read* file-write*", "(subpath {})", &tmp);
    r.rule(
        "allow",
        "network-bind network-inbound",
        "(local unix-socket (subpath {}))",
        &tmp,
    );
    r.rule(
        "allow",
        "network-outbound",
        "(remote unix-socket (subpath {}))",
        &tmp,
    );
    r.marked(marks);
    r.reach(net);
    r.done()
}

pub(crate) fn browse(args: &[String]) -> ExitCode {
    let [socket, program, args @ ..] = args else {
        return fail("usage: browse SOCKET PROGRAM ARGS");
    };
    match hand_over(socket, program, args) {
        Ok(code) => code,
        Err(e) => fail(&format!("no browser could be started: {e}")),
    }
}

fn hand_over(socket: &str, program: &str, args: &[String]) -> std::io::Result<ExitCode> {
    let mut told = SigSet::empty();
    for signal in [Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP] {
        told.add(signal);
    }
    told.thread_block()?;
    let mut stream = UnixStream::connect(socket)?;
    let piped = args
        .iter()
        .any(|a| switch(a) == Some("remote-debugging-pipe"));
    let pipes: Vec<RawFd> = (0..if piped { 5 } else { 3 }).collect();
    let line = serde_json::to_vec(&(program, args))?;
    sendmsg::<()>(
        stream.as_raw_fd(),
        &[IoSlice::new(&[0])],
        &[ControlMessage::ScmRights(&pipes)],
        MsgFlags::empty(),
        None,
    )?;
    let length = u32::try_from(line.len()).map_err(std::io::Error::other)?;
    stream.write_all(&length.to_be_bytes())?;
    stream.write_all(&line)?;
    let mut said = [TAKEN];
    stream.read_exact(&mut said)?;
    for fd in pipes.into_iter().filter(|fd| *fd > 2) {
        nix::unistd::close(fd)?;
    }
    let mut tell = stream.try_clone()?;
    std::thread::spawn(move || {
        while let Ok(signal) = told.wait() {
            let _ = tell.write_all(&[signal as u8]);
        }
    });
    stream.read_exact(&mut said)?;
    Ok(ExitCode::from(said[0]))
}

type Running = Mutex<Option<HashSet<i32>>>;

fn locked(running: &Running) -> MutexGuard<'_, Option<HashSet<i32>>> {
    running.lock().unwrap_or_else(|e| e.into_inner())
}

fn kill_browser(running: &Running, pid: i32, signal: Signal) {
    if locked(running).as_ref().is_some_and(|r| r.contains(&pid)) {
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}

pub(crate) fn serve(socket: &str, options: &[String]) -> ExitCode {
    let listener = match UnixListener::bind(socket) {
        Ok(l) => l,
        Err(e) => return fail(&format!("listening at {socket}: {e}")),
    };
    let running: Arc<Running> = Arc::new(Mutex::new(Some(HashSet::new())));
    let mut out = std::io::stdout();
    if out.write_all(READY.as_bytes()).is_err() || out.flush().is_err() {
        return fail("browsers: nobody listens");
    }
    std::thread::spawn({
        let (running, options) = (Arc::clone(&running), options.to_vec());
        move || {
            for stream in listener.incoming().flatten() {
                let (running, options) = (Arc::clone(&running), options.clone());
                std::thread::spawn(move || {
                    if let Err(e) = run(stream, &options, &running) {
                        eprintln!("x100-sandbox: a browser: {e}");
                    }
                });
            }
        }
    });
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    for pid in locked(&running).take().unwrap_or_default() {
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        let _ = nix::sys::wait::waitpid(Pid::from_raw(pid), None);
    }
    ExitCode::SUCCESS
}

fn run(mut stream: UnixStream, options: &[String], running: &Arc<Running>) -> std::io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("become-browser")
        .args(options)
        .stdin(Stdio::from(OwnedFd::from(stream.try_clone()?)))
        .stdout(Stdio::piped())
        .process_group(0);
    let mut child = {
        let mut running = locked(running);
        let Some(running) = running.as_mut() else {
            return Ok(());
        };
        let child = command.spawn()?;
        running.insert(child.id().cast_signed());
        child
    };
    drop(command);
    let pid = child.id().cast_signed();
    if let Some(mut taking) = child.stdout.take() {
        let _ = taking.read_to_end(&mut Vec::new());
    }
    let _ = stream.write_all(&[TAKEN]);
    let mut heard = stream.try_clone()?;
    std::thread::spawn({
        let running = Arc::clone(running);
        move || {
            let mut said = [0u8];
            while heard.read_exact(&mut said).is_ok() {
                if let Ok(signal) = Signal::try_from(i32::from(said[0])) {
                    kill_browser(&running, pid, signal);
                }
            }
            kill_browser(&running, pid, Signal::SIGKILL);
        }
    });
    until_exit(pid)?;
    let ended = {
        let mut running = locked(running);
        let Some(running) = running.as_mut() else {
            return Ok(());
        };
        running.remove(&pid);
        child.wait()?
    };
    let _ = stream.write_all(&[code(ended)]);
    stream.shutdown(std::net::Shutdown::Both)
}

fn code(ended: ExitStatus) -> u8 {
    let code = ended
        .code()
        .unwrap_or_else(|| 128 + ended.signal().unwrap_or_default());
    u8::try_from(code).unwrap_or(u8::MAX)
}

fn until_exit(pid: i32) -> std::io::Result<()> {
    let queue = Kqueue::new()?;
    match queue.kevent(&[exiting(pid)], &mut [], None) {
        Err(Errno::ESRCH) => return Ok(()),
        other => other?,
    };
    loop {
        match queue.kevent(&[], &mut [exiting(0)], None) {
            Err(Errno::EINTR) => {}
            Err(e) => return Err(e.into()),
            Ok(_) => return Ok(()),
        }
    }
}

pub(crate) fn take_pipes() -> Result<(String, Vec<String>), String> {
    let wrong = |e: Errno| format!("taking over the browser's files: {e}");
    let mut byte = [0u8];
    let mut room = nix::cmsg_space!([RawFd; 5]);
    let mut taken: Vec<RawFd> = Vec::new();
    let mut parts = [IoSliceMut::new(&mut byte)];
    let message =
        recvmsg::<()>(0, &mut parts, Some(&mut room), MsgFlags::empty()).map_err(wrong)?;
    let whole = !message.flags.contains(MsgFlags::MSG_CTRUNC);
    for part in message.cmsgs().map_err(wrong)? {
        if let ControlMessageOwned::ScmRights(fds) = part {
            taken.extend(fds);
        }
    }
    if !whole || ![3, 5].contains(&taken.len()) {
        return Err("a browser takes its three standard files and Playwright's two pipes".into());
    }
    let mut length = [0u8; 4];
    read_all(&mut length).map_err(wrong)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > LONGEST_LINE {
        return Err("the browser's arguments are too long".into());
    }
    let mut line = vec![0u8; length];
    read_all(&mut line).map_err(wrong)?;

    let mut held = Vec::new();
    for fd in &taken {
        held.push(fcntl(*fd, FcntlArg::F_DUPFD(ABOVE_PIPES)).map_err(wrong)?);
    }
    for fd in taken {
        nix::unistd::close(fd).map_err(wrong)?;
    }
    for (at, fd) in (0..).zip(&held) {
        nix::unistd::dup2(*fd, at).map_err(wrong)?;
        nix::unistd::close(*fd).map_err(wrong)?;
    }
    for at in (0..).take(held.len()) {
        let kind = SFlag::from_bits_truncate(fstat(at).map_err(wrong)?.st_mode);
        if kind & SFlag::S_IFMT == SFlag::S_IFDIR {
            return Err("a browser takes no open folder".into());
        }
    }
    let (program, mut args): (String, Vec<String>) =
        serde_json::from_slice(&line).map_err(|e| e.to_string())?;
    if !Path::new(&program).is_absolute() {
        return Err(format!("{program} is not a browser of x100's"));
    }
    if let Some(refused) = args.iter().find(|a| refused(a)) {
        return Err(format!(
            "{refused} would run or load another program, which x100 does not let the browser do"
        ));
    }
    if !args.iter().any(|a| switch(a) == Some("no-sandbox")) {
        args.insert(0, "--no-sandbox".into());
    }
    Ok((program, args))
}

fn read_all(mut into: &mut [u8]) -> Result<(), Errno> {
    while !into.is_empty() {
        match nix::unistd::read(0, into) {
            Ok(0) => return Err(Errno::EPIPE),
            Ok(n) => into = &mut into[n..],
            Err(Errno::EINTR) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn switch(arg: &str) -> Option<&str> {
    let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    Some(name.split_once('=').map_or(name, |(name, _)| name))
}

fn refused(arg: &str) -> bool {
    switch(arg).is_some_and(|s| REFUSED.contains(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_that_names_a_program_is_refused_however_it_is_written() {
        for arg in [
            "--browser-subprocess-path=/tmp/x",
            "-browser-subprocess-path=/tmp/x",
            "--gpu-launcher",
        ] {
            assert!(refused(arg), "{arg}");
        }
        for arg in [
            "--no-sandbox",
            "--user-data-dir=/tmp/gpu-launcher",
            "gpu-launcher",
            "https://x/--gpu-launcher=1",
        ] {
            assert!(!refused(arg), "{arg}");
        }
    }

    #[test]
    fn the_browser_loads_no_library_an_agent_could_write() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let spec = SandboxSpec {
            name: "browser-test".into(),
            dir: base.join("sb"),
            worktree: work.clone(),
            programs: Vec::new(),
            paths: Vec::new(),
            endpoints: Vec::new(),
            network: false,
        };
        let layout = Layout::make(&spec).unwrap();
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let cc = |name: &Path, flags: &[&str], source: &str| {
            let from = work.join("source.c");
            std::fs::write(&from, source).unwrap();
            let done = Command::new("cc")
                .args(flags)
                .arg("-o")
                .args([name, &from])
                .status()
                .unwrap();
            assert!(done.success());
        };
        let loads = bundle.join("loads");
        cc(
            &loads,
            &[],
            "#include <dlfcn.h>\nint main(int n, char **a) { return dlopen(a[1], RTLD_NOW) ? 0 : 9; }",
        );
        let places = [&work, &layout.tmp, &bundle].map(|d| d.join("own.dylib"));
        for library in &places {
            cc(library, &["-dynamiclib"], "int own(void) { return 1; }");
        }
        let marks = Marks::at(base.join("marks"));
        marks.make().unwrap();
        let net = Net {
            daemon: &[],
            agent: &[],
            browser: None,
        };
        let made = profile(&spec, &layout, &marks, &net, std::slice::from_ref(&loads));
        let loaded = |program: &Path, library: &Path| {
            Command::new(crate::seatbelt::SANDBOX_EXEC)
                .args(["-p", &made.text])
                .args(made.defined())
                .args(["-D", "MARK=/dev/null"])
                .args([program, library])
                .output()
                .unwrap()
                .status
                .code()
        };
        let [in_work, in_tmp, in_bundle] = places.each_ref().map(|p| loaded(&loads, p));
        assert_eq!((in_work, in_tmp, in_bundle), (Some(9), Some(9), Some(0)));
        assert_eq!(loaded(Path::new("/usr/bin/true"), &work), Some(71));
    }

    #[test]
    fn the_shown_folder_holds_a_stand_in_for_each_build_and_links_the_rest() {
        let base = tempfile::tempdir().unwrap();
        let installed = base.path().join("ms-playwright");
        let headless = installed.join("chromium_headless_shell-1/chrome-headless-shell-mac-arm64");
        let full = installed.join("chromium-1/chrome-mac/Chrome.app/Contents/MacOS");
        for dir in [&headless, &full, &installed.join("ffmpeg-1")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(headless.join("chrome-headless-shell"), "real").unwrap();
        std::fs::write(full.join("Chrome"), "real").unwrap();
        for build in ["chromium_headless_shell-1", "chromium-1"] {
            std::fs::write(installed.join(build).join("INSTALLATION_COMPLETE"), "").unwrap();
        }
        let shown = base.path().join("shown");
        let (helper, socket) = (Path::new("/o'dd/helper"), Path::new("/s/b"));
        for _ in 0..2 {
            let programs = show(&installed, &shown, helper, socket).unwrap();
            assert_eq!(programs, [real(&headless.join("chrome-headless-shell"))]);
        }
        let read = |p: &Path| {
            std::fs::read_to_string(shown.join(p.strip_prefix(&installed).unwrap())).unwrap()
        };
        let stand_in = read(&headless.join("chrome-headless-shell"));
        assert!(
            stand_in.contains("exec '/o'\\''dd/helper' browse '/s/b' '"),
            "{stand_in}"
        );
        assert!(read(&full.join("Chrome")).contains("only the headless Chromium"));
        assert!(shown.join("chromium-1/INSTALLATION_COMPLETE").is_file());
        assert!(shown.join("ffmpeg-1").is_symlink());
    }
}
