use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::browser::Browsers;
use crate::expose::Ways;
use crate::marks::Marks;
use crate::ports::{AGENT_PORTS, DAEMON_PORTS, Ports};
use crate::toolchain::{LOCKS_CARGO_GOES_ON_WITHOUT, cargo_home};
use crate::{
    Access, Backend, CommandLine, Enter, Error, Layout, Mount, Placing, ProcessId, Sandbox,
    SandboxSpec, Source, io, mounts, watcher,
};

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

const ENV: &str = "/usr/bin/env";

const LOOKS_MISSING: &str = "file-read* file-write* (with errno ENOENT)";

const LOWERS_ONLY_ITS_OWN_PRIORITY: &str = "(allow system-sched (target self))\n";

const SYSTEM_TREES: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/System",
    "/Library/Developer",
    "/Applications/Xcode.app",
    "/opt/homebrew",
    "/private/etc",
    "/private/var/db/timezone",
    "/private/var/db/dyld",
    "/private/var/select",
];

const SYSTEM_FILES: &[&str] = &[
    "/private/var/db/xcode_select_link",
    "/Library/Preferences/com.apple.dt.Xcode.plist",
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
    "/dev/dtracehelper",
];

const SYSTEM_LINKS: &[&str] = &["/tmp", "/var", "/etc"];

const DEVICES_WRITTEN: &[&str] = &["/dev/null", "/dev/tty", "/dev/dtracehelper"];

const TERMINALS: &str = "^/dev/tty(s[0-9]+)?$";

const CLOSED: &str = r##"(deny mach-lookup
  (global-name-prefix "")
  (local-name-prefix "")
  (xpc-service-name-prefix ""))
(deny mach-register
  (global-name-prefix "")
  (local-name-prefix ""))
(deny process-info*)
(allow process-info*
  (target self)
  (target same-sandbox))
(deny sysctl-read
  (sysctl-name-prefix "kern.procargs")
  (sysctl-name-prefix "kern.proc.")
  (sysctl-name-regex #"^net\..*pcblist"))
(deny iokit-get-properties
  (iokit-property-regex #".*"))
(deny syscall-unix
  (syscall-number SYS_shmget SYS_shmsys SYS_semget SYS_semsys SYS_msgget SYS_msgsys))
(deny syscall-unix
  (syscall-number SYS_fsgetpath SYS_fsgetpath_ext SYS_openbyid_np SYS_searchfs))
(allow syscall-unix (require-all
  (syscall-number SYS_fsgetpath)
  (process-path "/Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild")))
(deny network-outbound
  (literal "/private/var/run/syslog"))
"##;

const SERVICES_KEEP: &[&str] = &[
    "/opt/homebrew/var",
    "/opt/homebrew/etc",
    "/usr/local/var",
    "/usr/local/etc",
];

const PROGRAMS_NEED: &[&str] = &[
    "/opt/homebrew/etc/ca-certificates",
    "/opt/homebrew/etc/gitconfig",
    "/opt/homebrew/etc/openssl@",
    "/usr/local/etc/ca-certificates",
    "/usr/local/etc/gitconfig",
    "/usr/local/etc/openssl@",
];

const OPENSSL_KEYS: &str = "^/(opt/homebrew|usr/local)/etc/openssl@[^/]*/private(/|$)";

pub(crate) const SEARCH_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[derive(Debug, Clone)]
pub struct Seatbelt {
    pub helper: PathBuf,
    pub daemon_ports: usize,
    pub agent_ports: usize,
    pub browsers: Option<PathBuf>,
}

impl Seatbelt {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        Self {
            helper: helper.into(),
            daemon_ports: DAEMON_PORTS,
            agent_ports: AGENT_PORTS,
            browsers: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub text: String,
    pub params: Vec<(String, String)>,
}

impl Profile {
    pub(crate) fn defined(&self) -> impl Iterator<Item = String> {
        self.params
            .iter()
            .flat_map(|(k, v)| ["-D".into(), format!("{k}={v}")])
    }
}

#[derive(Default)]
pub(crate) struct Rules {
    pub text: String,
    params: Vec<(String, String)>,
}

impl Rules {
    pub(crate) fn rule(&mut self, verdict: &str, ops: &str, filter: &str, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut filters = Vec::new();
        for p in paths {
            let name = format!("P{}", self.params.len());
            filters.push(filter.replace("{}", &format!("(param \"{name}\")")));
            self.params.push((name, p.display().to_string()));
        }
        self.text
            .push_str(&format!("({verdict} {ops}\n  {})\n", filters.join("\n  ")));
    }

    fn ports(&mut self, ops: &str, side: &str, ports: &[u16]) {
        if ports.is_empty() {
            return;
        }
        let filters: Vec<String> = ports
            .iter()
            .map(|p| format!("({side} ip \"localhost:{p}\")"))
            .collect();
        self.text
            .push_str(&format!("(allow {ops}\n  {})\n", filters.join("\n  ")));
    }

    fn services_keep(&mut self, within: &Path) {
        let inside = |paths: &[&str]| -> Vec<PathBuf> {
            let paths = paths.iter().map(PathBuf::from);
            paths
                .filter(|p| p.starts_with(within) && p != within)
                .collect()
        };
        let kept = inside(SERVICES_KEEP);
        if kept.is_empty() {
            return;
        }
        self.rule("deny", "file-read*", "(subpath {})", &kept);
        self.rule("allow", "file-read-metadata", "(subpath {})", &kept);
        self.rule("allow", "file-read*", "(prefix {})", &inside(PROGRAMS_NEED));
        self.rule("deny", "file-read*", "(regex {})", &[OPENSSL_KEYS.into()]);
    }

    pub(crate) fn marked(&mut self, marks: &Marks) {
        self.rule("allow", "file-read*", "(literal {})", &[marks.sandbox()]);
        self.text
            .push_str("(allow file-read*\n  (literal (param \"MARK\")))\n");
    }

    pub(crate) fn reach(&mut self, net: &Net) {
        self.ports("network-outbound", "remote", net.daemon);
        self.ports("network-bind network-inbound", "local", net.agent);
        self.ports("network-outbound", "remote", net.agent);
    }

    pub(crate) fn done(self) -> Profile {
        Profile {
            text: self.text,
            params: self.params,
        }
    }
}

pub(crate) fn real(path: &Path) -> PathBuf {
    if let Ok(found) = path.canonicalize() {
        return found;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => real(parent).join(name),
        _ => path.to_path_buf(),
    }
}

pub(crate) fn ancestors<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths
        .into_iter()
        .flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn covers(m: &Mount, at: &Path, path: &Path) -> bool {
    match m.source {
        Source::Prefix => path
            .as_os_str()
            .as_bytes()
            .starts_with(at.as_os_str().as_bytes()),
        _ => path.starts_with(at),
    }
}

fn holding_kept(shown: &[(Mount, PathBuf)]) -> Vec<PathBuf> {
    let writable = |path: &Path| {
        shown.iter().any(|(m, at)| {
            m.access == Access::ReadWrite && m.source != Source::Nothing && covers(m, at, path)
        })
    };
    let kept = shown.iter().filter(|(m, _)| {
        m.source == Source::Nothing || (m.access == Access::ReadOnly && m.source != Source::Prefix)
    });
    let mut out: Vec<PathBuf> = kept
        .flat_map(|(_, at)| at.ancestors().skip(1).take_while(|a| writable(a)))
        .map(Path::to_path_buf)
        .collect();
    out.sort();
    out.dedup();
    out
}

pub(crate) fn existing(paths: &[&str]) -> Vec<PathBuf> {
    paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.symlink_metadata().is_ok())
        .collect()
}

pub(crate) struct Net<'a> {
    pub daemon: &'a [u16],
    pub agent: &'a [u16],
}

pub(crate) fn profile(
    spec: &SandboxSpec,
    layout: &Layout,
    helper: &Path,
    marks: &Marks,
    net: &Net,
) -> Profile {
    let mut r = Rules::default();
    r.text.push_str(&format!(
        "(version 1)\n(deny default)\n(deny {LOOKS_MISSING})\n(import \"system.sb\")\n(allow process-fork process-exec)\n"
    ));
    r.text.push_str(LOWERS_ONLY_ITS_OWN_PRIORITY);
    r.text.push_str("(allow signal (target same-sandbox))\n");
    r.text.push_str(CLOSED);
    let trees = existing(SYSTEM_TREES);
    let files = existing(SYSTEM_FILES);

    let mut shown: Vec<(Mount, PathBuf)> = mounts(spec, layout)
        .into_iter()
        .chain([Mount::read_write(&layout.tmp)])
        .map(|m| {
            let at = real(&m.path);
            (m, at)
        })
        .collect();
    shown.sort_by_key(|(_, at)| at.components().count());
    let mut named = vec![helper.to_path_buf()];
    for (m, at) in &shown {
        named.extend([m.path.clone(), at.clone()]);
    }
    let mut metadata = ancestors(named.iter().chain(&trees).chain(&files));
    metadata.extend(named.into_iter().filter(|p| p.is_symlink()));
    metadata.extend(existing(SYSTEM_LINKS));
    metadata.sort();
    metadata.dedup();

    r.rule("allow", "file-read*", "(subpath {})", &trees);
    r.services_keep(Path::new("/"));
    r.rule("allow", "file-read*", "(literal {})", &files);
    r.rule(
        "allow",
        "file-write-data",
        "(literal {})",
        &existing(DEVICES_WRITTEN),
    );
    r.rule("allow", "file-ioctl", "(regex {})", &[TERMINALS.into()]);
    r.rule("allow", "file-read-metadata", "(literal {})", &metadata);
    r.rule(
        "allow",
        "file-read-metadata",
        "(subpath {})",
        &[real(&spec.dir.join("processes"))],
    );
    r.rule("allow", "file-read*", "(literal {})", &[real(helper)]);
    let unmovable = holding_kept(&shown);
    let locks = cargo_locks(&shown);
    let is_a_program = |m: &Mount| {
        spec.programs.contains(&m.path) && !spec.paths.iter().any(|shared| shared.path == m.path)
    };
    for (m, at) in shown {
        let at = [at];
        if m.source == Source::Prefix {
            let ops = match m.access {
                Access::ReadOnly => "file-read*",
                Access::ReadWrite => "file-read* file-write*",
            };
            r.rule("allow", ops, "(prefix {})", &at);
            continue;
        }
        match (&m.source, m.access) {
            (Source::Nothing, _) => {
                r.rule("deny", LOOKS_MISSING, "(subpath {})", &at);
                r.rule(
                    "deny",
                    "network-bind network-inbound",
                    "(local unix-socket (subpath {}))",
                    &at,
                );
                r.rule(
                    "deny",
                    "network-outbound",
                    "(remote unix-socket (subpath {}))",
                    &at,
                );
            }
            (_, Access::ReadOnly) => {
                r.rule("allow", "file-read*", "(subpath {})", &at);
                r.rule("deny", "file-write*", "(subpath {})", &at);
                if is_a_program(&m) {
                    r.services_keep(&at[0]);
                }
            }
            (_, Access::ReadWrite) => {
                r.rule("allow", "file-read* file-write*", "(subpath {})", &at);
                r.rule(
                    "allow",
                    "network-bind network-inbound",
                    "(local unix-socket (subpath {}))",
                    &at,
                );
                r.rule(
                    "allow",
                    "network-outbound",
                    "(remote unix-socket (subpath {}))",
                    &at,
                );
            }
        }
    }
    r.rule("deny", "file-read* file-write*", "(literal {})", &locks);
    r.rule("deny", "file-write-unlink", "(literal {})", &unmovable);
    r.rule("deny", LOOKS_MISSING, "(subpath {})", &[real(marks.dir())]);
    r.marked(marks);
    r.rule(
        "allow",
        "file-read-metadata",
        "(literal {})",
        &[marks.gate()],
    );
    r.reach(net);
    r.done()
}

fn cargo_locks(shown: &[(Mount, PathBuf)]) -> Vec<PathBuf> {
    let seen: Vec<PathBuf> = shown
        .iter()
        .filter(|(m, _)| m.source != Source::Nothing)
        .map(|(_, at)| at.clone())
        .collect();
    let Some(home) = cargo_home(&seen) else {
        return Vec::new();
    };
    LOCKS_CARGO_GOES_ON_WITHOUT
        .iter()
        .map(|lock| real(&home.join(lock)))
        .collect()
}

fn refuse(spec: &SandboxSpec) -> Result<(), Error> {
    if let Some(m) = spec
        .paths
        .iter()
        .find(|m| matches!(m.source, Source::Host(_)))
    {
        return Err(Error::Spec(format!(
            "{} would be shown from another place, which Seatbelt cannot do: a path can only be \
             allowed or denied where it is",
            m.path.display()
        )));
    }
    if spec.network {
        return Err(Error::Spec(
            "Seatbelt gives a sandbox none of the host's network: it reaches the host only at the \
             addresses x100 forwards to it"
                .into(),
        ));
    }
    Ok(())
}

fn nameable(helper: &Path) -> Result<(), Error> {
    if helper.is_absolute() && !helper.as_os_str().as_encoded_bytes().contains(&b'=') {
        return Ok(());
    }
    Err(Error::Spec(format!(
        "the sandbox's helper {} must have an absolute path with no = in it, or {ENV} would take it \
         for a variable",
        helper.display()
    )))
}

fn developer_bin() -> Option<PathBuf> {
    let out = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .ok()?;
    let dir = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    let bin = dir.join("usr/bin");
    bin.join("git").is_file().then_some(bin)
}

fn prefix(profile: &Profile, gate: &Path, tmp: &Path, developer: Option<&Path>) -> Vec<OsString> {
    let mut a: Vec<OsString> = profile.defined().map(OsString::from).collect();
    let path = match developer {
        Some(_) => format!(" PATH=\"$3:${{PATH:-{SEARCH_PATH}}}\""),
        None => String::new(),
    };
    let shown = if developer.is_some() { 3 } else { 2 };
    let setup = format!(
        "[ -e \"$1\" ] || {{ echo 'x100: this sandbox has ended' >&2; exit 125; }}; \
         export TMPDIR=\"$2\" CLAUDE_CODE_TMPDIR=\"$2\"{path}; shift {shown}; exec \"$@\""
    );
    a.extend([
        "/bin/sh".into(),
        "-c".into(),
        setup.into(),
        "x100-sandbox".into(),
        gate.into(),
    ]);
    let mut tmp = tmp.as_os_str().to_owned();
    tmp.push("/");
    a.push(tmp);
    if let Some(d) = developer {
        a.push(d.into());
    }
    a
}

#[async_trait]
impl Backend for Seatbelt {
    fn placing(&self) -> Placing {
        Placing::InPlace
    }

    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error> {
        refuse(&spec)?;
        nameable(&self.helper)?;
        if !Path::new(SANDBOX_EXEC).is_file() {
            return Err(Error::Spec(format!(
                "{SANDBOX_EXEC} is not on this machine, so no sandbox can be made"
            )));
        }
        let layout = Layout::make(&spec)?;
        let ports = Arc::new(Ports::open(self.daemon_ports, self.agent_ports).await?);
        let net = Net {
            daemon: ports.daemon(),
            agent: ports.agent(),
        };
        let own = spec.dir.join(OWN);
        std::fs::create_dir_all(&own).map_err(io(format!("making {}", own.display())))?;
        let marks = marks_in(&spec.dir);
        marks.make()?;
        let browsers = self
            .browsers
            .as_deref()
            .filter(|installed| installed.is_dir())
            .map(|installed| Browsers::open(installed, &own))
            .transpose()?;
        let mut shown = spec.clone();
        shown
            .paths
            .extend(browsers.iter().flat_map(Browsers::mounts));
        let made = profile(&shown, &layout, &self.helper, &marks, &net);
        let file = own.join("profile.sb");
        std::fs::write(&file, &made.text).map_err(io(format!("writing {}", file.display())))?;
        let (watcher, held) = self.watch(&marks).await?;
        let enter = Enterer {
            helper: self.helper.clone(),
            file,
            prefix: prefix(
                &made,
                &marks.gate(),
                &real(&layout.tmp),
                developer_bin().as_deref(),
            ),
            marks,
            held: Mutex::new(Some(held)),
            browsers: browsers.map(|b| b.shown),
        };
        let sandbox = Sandbox::assemble(
            spec,
            layout,
            Arc::new(enter),
            watcher,
            ports as Arc<dyn Ways>,
        )
        .await?;
        match self.prove(&sandbox).await {
            Ok(()) => Ok(sandbox),
            Err(e) => {
                let _ = sandbox.destroy().await;
                Err(e)
            }
        }
    }
}

const OWN: &str = "seatbelt";

fn marks_in(sandbox: &Path) -> Marks {
    Marks::at(real(&sandbox.join(OWN)).join("marks"))
}

impl Seatbelt {
    pub async fn end_leftovers(&self, sandboxes: &Path) -> Result<(), Error> {
        let sandboxes = sandboxes.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let entries = match std::fs::read_dir(&sandboxes) {
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                entries => entries.map_err(io(format!("reading {}", sandboxes.display())))?,
            };
            for entry in entries {
                let entry = entry.map_err(io(format!("reading {}", sandboxes.display())))?;
                if entry.path().join(OWN).is_dir() {
                    marks_in(&entry.path()).end_all()?;
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| Error::Spec(e.to_string()))?
    }

    async fn watch(&self, marks: &Marks) -> Result<(Child, ChildStdin), Error> {
        let starting = x100_core::starting::lasting();
        let mut watcher = Command::new(&self.helper)
            .arg("watch")
            .arg(marks.dir())
            .env_clear()
            .env("PATH", SEARCH_PATH)
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .process_group(0)
            .spawn()
            .map_err(io("starting the sandbox's watcher"))?;
        drop(starting);
        let (Some(held), Some(says)) = (watcher.stdin.take(), watcher.stdout.take()) else {
            return Err(Error::Spec("the sandbox's watcher has no pipes".into()));
        };
        let said = first_line(says).await?;
        if said != watcher::READY {
            return Err(Error::Spec(format!(
                "the sandbox's watcher did not start: it said {said:?}"
            )));
        }
        Ok((watcher, held))
    }

    async fn prove(&self, sandbox: &Sandbox) -> Result<(), Error> {
        let cannot = |why: &str| {
            Error::Spec(format!(
                "a sandbox on this machine cannot be ended, so none is made: {why}"
            ))
        };
        let line = sandbox.wrap().apply(CommandLine {
            program: self.helper.clone(),
            args: vec!["linger".into()],
        });
        let mut command = Command::new(&line.program)
            .args(&line.args)
            .env_clear()
            .env("PATH", SEARCH_PATH)
            .current_dir(sandbox.worktree())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(io(format!("starting {SANDBOX_EXEC}")))?;
        let (Some(held), Some(says)) = (command.stdin.take(), command.stdout.take()) else {
            return Err(cannot("a command in it has no pipes"));
        };
        let said = first_line(says).await?;
        let Ok(detached) = said.parse::<i32>() else {
            drop(held);
            let out = command.wait_with_output().await;
            let why = out.map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned());
            return Err(cannot(&format!(
                "a command in it did not run: {}",
                why.unwrap_or_default()
            )));
        };
        let marks = marks_in(sandbox.dir());
        let me = std::process::id().cast_signed();
        if !marks.holds(&marks.sandbox(), detached)? {
            return Err(cannot("a process that detached itself is not found"));
        }
        if marks.holds(&marks.sandbox(), me)? {
            return Err(cannot("a process outside it is taken for one of its own"));
        }
        drop(held);
        let _ = command.wait().await;
        let until = Instant::now() + PROOF_TAKES;
        while marks.holds(&marks.sandbox(), detached)? {
            if Instant::now() >= until {
                return Err(cannot("a process that detached itself was not ended"));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    }
}

const PROOF_TAKES: Duration = Duration::from_secs(10);

async fn first_line(says: ChildStdout) -> Result<String, Error> {
    let mut line = String::new();
    tokio::time::timeout(PROOF_TAKES, BufReader::new(says).read_line(&mut line))
        .await
        .map_err(|_| Error::Spec("the sandbox did not start in time".into()))?
        .map_err(io("starting the sandbox"))?;
    Ok(line.trim().to_owned())
}

struct Enterer {
    helper: PathBuf,
    file: PathBuf,
    prefix: Vec<OsString>,
    marks: Marks,
    held: Mutex<Option<ChildStdin>>,
    browsers: Option<PathBuf>,
}

impl Enter for Enterer {
    fn command(&self, line: CommandLine, id: Option<ProcessId>) -> CommandLine {
        let mut args: Vec<OsString> = vec![
            self.helper.clone().into(),
            "confine".into(),
            "--marks".into(),
            self.marks.dir().into(),
            "--profile".into(),
            self.file.clone().into(),
        ];
        if let Some(id) = id {
            args.extend(["--name".into(), id.to_string().into()]);
        }
        args.push("--".into());
        args.extend(self.prefix.iter().cloned());
        args.push(line.program.into_os_string());
        args.extend(line.args);
        CommandLine {
            program: ENV.into(),
            args,
        }
    }

    fn finish(&self, id: ProcessId) -> Result<(), Error> {
        self.marks.end_command(&id.to_string())
    }

    fn end(&self) -> Result<(), Error> {
        self.marks.end_all()
    }

    fn browsers(&self) -> Option<&Path> {
        self.browsers.as_deref()
    }

    fn let_go(&self, _anchor: u32) {
        if let Ok(mut held) = self.held.lock() {
            held.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_NET: Net = Net {
        daemon: &[],
        agent: &[],
    };

    fn spec_in(base: &Path) -> SandboxSpec {
        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        SandboxSpec {
            name: "seatbelt-test".into(),
            dir: base.join("sb"),
            worktree: work,
            programs: Vec::new(),
            paths: Vec::new(),
            endpoints: Vec::new(),
            network: false,
        }
    }

    fn name_of<'a>(made: &'a Profile, path: &Path) -> &'a str {
        let path = real(path).display().to_string();
        made.params
            .iter()
            .find(|(_, v)| *v == path)
            .map(|(k, _)| k.as_str())
            .unwrap_or_else(|| panic!("{path} is not a parameter: {made:?}"))
    }

    #[test]
    fn no_path_is_pasted_into_the_profile_text() {
        let base = tempfile::tempdir().unwrap();
        let odd = base.path().join("a\") (allow default) (\"b");
        std::fs::create_dir_all(&odd).unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::read_only(&odd)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let written = made.text.replace(CLOSED, "");
        assert!(!written.contains("allow default"), "{written}");
        assert!(!written.contains('/'), "{written}");
        name_of(&made, &odd);
    }

    fn names_of(made: &Profile, path: &Path) -> Vec<String> {
        let path = real(path).display().to_string();
        made.params
            .iter()
            .filter(|(_, v)| *v == path)
            .map(|(k, _)| format!("\"{k}\""))
            .collect()
    }

    fn rules_naming<'a>(made: &'a Profile, path: &Path) -> Vec<&'a str> {
        let names = names_of(made, path);
        made.text
            .split("\n(")
            .filter(|rule| names.iter().any(|n| rule.contains(n.as_str())))
            .collect()
    }

    fn rule_at(made: &Profile, path: &Path, verdict: &str) -> usize {
        let names = names_of(made, path);
        made.text
            .split("\n(")
            .position(|rule| {
                rule.starts_with(verdict) && names.iter().any(|n| rule.contains(n.as_str()))
            })
            .unwrap_or_else(|| panic!("no {verdict} rule names {}: {}", path.display(), made.text))
    }

    #[test]
    fn a_deeper_path_decides_over_the_folder_around_it() {
        let base = tempfile::tempdir().unwrap();
        let mut spec = spec_in(base.path());
        let secret = spec.worktree.join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        let marker = spec.worktree.join(".git");
        std::fs::write(&marker, "gitdir: elsewhere\n").unwrap();
        let store = base.path().join("store");
        let heads = store.join("refs/heads");
        std::fs::create_dir_all(&heads).unwrap();
        spec.paths = vec![
            Mount::read_only(&store),
            Mount::read_write(&heads),
            Mount::hidden(&secret),
            Mount::read_only(&marker),
        ];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let work = rule_at(&made, &spec.worktree, "allow file-read* file-write*");
        assert!(rule_at(&made, &secret, "deny file-read* file-write*") > work);
        assert!(rule_at(&made, &marker, "deny file-write*") > work);
        let store_denied = rule_at(&made, &store, "deny file-write*");
        assert!(rule_at(&made, &heads, "allow file-read* file-write*") > store_denied);
    }

    fn profile_of(spec: &SandboxSpec) -> Profile {
        let layout = Layout::make(spec).unwrap();
        profile(
            spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        )
    }

    #[test]
    fn cargos_locks_are_refused_plainly_wherever_its_registry_is_shown_from() {
        let base = tempfile::tempdir().unwrap();
        let cargo = base.path().join("home/.cargo");
        let registry = cargo.join("registry");
        std::fs::create_dir_all(&registry).unwrap();
        let routes: [(Vec<PathBuf>, Vec<Mount>); 2] = [
            (vec![registry.clone()], Vec::new()),
            (Vec::new(), vec![Mount::read_only(&registry)]),
        ];
        for (programs, paths) in routes {
            let mut spec = spec_in(base.path());
            spec.programs = programs;
            spec.paths = paths;
            let made = profile_of(&spec);
            let shown = rule_at(&made, &registry, "allow file-read*");
            for lock in LOCKS_CARGO_GOES_ON_WITHOUT {
                let at = rule_at(&made, &cargo.join(lock), "deny file-read* file-write*\n");
                assert!(at > shown, "{lock}: {}", made.text);
            }
        }
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::hidden(&registry)];
        let made = profile_of(&spec);
        assert!(names_of(&made, &cargo.join(".package-cache")).is_empty());
    }

    #[test]
    fn a_writable_folder_around_a_kept_path_cannot_be_moved_or_removed() {
        let base = tempfile::tempdir().unwrap();
        let mut spec = spec_in(base.path());
        let marker = spec.worktree.join(".git");
        std::fs::write(&marker, "gitdir: elsewhere\n").unwrap();
        let store = base.path().join("store");
        let (objects, refs, logs) = (
            store.join("objects"),
            store.join("refs"),
            store.join("logs"),
        );
        let settled = refs.join("x100/settled");
        for d in [&objects, &settled, &logs] {
            std::fs::create_dir_all(d).unwrap();
        }
        spec.paths = vec![
            Mount::read_only(&store),
            Mount::named(&objects, Access::ReadWrite),
            Mount::named(objects.join("info"), Access::ReadOnly),
            Mount::named(&refs, Access::ReadWrite),
            Mount::named(&settled, Access::ReadOnly),
            Mount::named(&logs, Access::ReadWrite),
            Mount::read_only(&marker),
        ];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let unlink = "deny file-write-unlink";
        let between = refs.join("x100");
        for (holder, mount) in [
            (&objects, &objects),
            (&refs, &refs),
            (&between, &refs),
            (&spec.worktree, &spec.worktree),
        ] {
            let allowed = rule_at(&made, mount, "allow file-read* file-write*");
            assert!(
                rule_at(&made, holder, unlink) > allowed,
                "{}",
                holder.display()
            );
        }
        for free in [&store, &logs, &layout.home, &settled] {
            let named = rules_naming(&made, free);
            assert!(
                !named.iter().any(|r| r.starts_with(unlink)),
                "{}",
                free.display()
            );
        }
    }

    #[test]
    fn a_name_that_does_not_exist_yet_is_allowed_where_it_would_be() {
        let base = tempfile::tempdir().unwrap();
        let mut spec = spec_in(base.path());
        let lock = base.path().join("store/HEAD.lock");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        spec.paths = vec![Mount::named(&lock, Access::ReadWrite)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let real_lock = real(&lock);
        assert_eq!(real_lock.file_name().unwrap(), "HEAD.lock");
        assert!(real_lock.parent().unwrap().exists());
        rule_at(&made, &lock, "allow file-read* file-write*");
    }

    #[test]
    fn the_worktree_home_and_tmp_are_writable_and_a_shown_path_only_readable() {
        let base = tempfile::tempdir().unwrap();
        let shown = base.path().join("shown");
        std::fs::create_dir_all(&shown).unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::read_only(&shown)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        for p in [&spec.worktree, &layout.home, &layout.tmp] {
            rule_at(&made, p, "allow file-read* file-write*");
        }
        rule_at(&made, &shown, "allow file-read*");
        rule_at(&made, &shown, "deny file-write*");
        assert!(
            !rules_naming(&made, &shown)
                .iter()
                .any(|r| r.starts_with("allow") && r.contains("file-write*")),
            "{}",
            made.text
        );
    }

    #[test]
    fn what_homebrews_services_keep_is_not_read_but_its_certificates_are() {
        let base = tempfile::tempdir().unwrap();
        let spec = spec_in(base.path());
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let programs = rule_at(&made, Path::new("/usr"), "allow file-read*");
        for kept in SERVICES_KEEP {
            let denied = rule_at(&made, Path::new(kept), "deny file-read*");
            assert!(denied > programs, "{kept}");
            for needed in PROGRAMS_NEED.iter().filter(|p| p.starts_with(kept)) {
                assert!(
                    rule_at(&made, Path::new(needed), "allow file-read*") > denied,
                    "{needed}"
                );
            }
        }
    }

    #[test]
    fn a_program_shown_whole_does_not_show_what_services_keep_in_it() {
        let base = tempfile::tempdir().unwrap();
        let homebrew = Path::new("/opt/homebrew");
        let kept = [
            (Path::new("/opt/homebrew/etc"), "deny file-read*"),
            (Path::new("/opt/homebrew/var"), "deny file-read*"),
            (Path::new(OPENSSL_KEYS), "deny file-read*"),
        ];
        let last = |made: &Profile, path: &Path, verdict: &str| {
            let names = names_of(made, path);
            made.text
                .split("\n(")
                .collect::<Vec<_>>()
                .iter()
                .rposition(|rule| {
                    rule.starts_with(verdict) && names.iter().any(|n| rule.contains(n.as_str()))
                })
        };
        let mut spec = spec_in(base.path());
        spec.programs = vec![homebrew.to_path_buf()];
        let made = profile_of(&spec);
        for (path, verdict) in kept {
            assert!(
                last(&made, path, verdict) > last(&made, homebrew, "allow file-read*"),
                "{}: {}",
                path.display(),
                made.text
            );
        }

        spec.paths = vec![Mount::read_only("/opt/homebrew/etc")];
        let made = profile_of(&spec);
        let shared = last(&made, kept[0].0, "allow file-read*\n");
        assert!(shared > last(&made, kept[0].0, "deny file-read*"));
        assert!(last(&made, kept[1].0, "deny file-read*") > last(&made, homebrew, "allow"));

        spec.paths = vec![Mount::read_only(homebrew)];
        let made = profile_of(&spec);
        assert!(last(&made, homebrew, "allow file-read*") > last(&made, kept[1].0, "deny"));
    }

    #[test]
    fn a_path_shown_from_another_place_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::bound(
            base.path(),
            "/x100/orchestration",
            Access::ReadWrite,
        )];
        let refused = refuse(&spec).unwrap_err().to_string();
        assert!(refused.contains("/x100/orchestration"), "{refused}");
    }

    #[test]
    fn the_hosts_network_is_refused_and_its_addresses_are_not() {
        let base = tempfile::tempdir().unwrap();
        let spec = SandboxSpec {
            network: true,
            ..spec_in(base.path())
        };
        assert!(refuse(&spec).is_err());
        let spec = SandboxSpec {
            endpoints: vec!["127.0.0.1:9".parse().unwrap()],
            ..spec_in(base.path())
        };
        refuse(&spec).unwrap();
    }

    #[test]
    fn the_daemons_ports_are_only_reached_and_the_agents_are_served_and_reached() {
        let base = tempfile::tempdir().unwrap();
        let spec = spec_in(base.path());
        let layout = Layout::make(&spec).unwrap();
        let net = Net {
            daemon: &[41001, 41002],
            agent: &[21001],
        };
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &net,
        );
        let rules: Vec<&str> = made
            .text
            .split("\n(")
            .filter(|r| r.contains(" ip "))
            .collect();
        assert_eq!(rules.len(), 3, "{}", made.text);
        assert!(
            rules[0].starts_with("allow network-outbound"),
            "{}",
            rules[0]
        );
        assert!(rules[0].contains("(remote ip \"localhost:41001\")"));
        assert!(rules[0].contains("(remote ip \"localhost:41002\")"));
        assert!(rules[1].starts_with("allow network-bind network-inbound"));
        assert_eq!(rules[1].matches("localhost:").count(), 1, "{}", rules[1]);
        assert!(rules[1].contains("(local ip \"localhost:21001\")"));
        assert!(rules[2].starts_with("allow network-outbound"));
        assert!(rules[2].contains("(remote ip \"localhost:21001\")"));
        assert!(!made.text.contains(":*"), "{}", made.text);
        assert!(!made.text.contains("\"*"), "{}", made.text);
    }

    #[test]
    fn a_command_that_starts_after_the_gate_closed_runs_nothing() {
        let base = tempfile::tempdir().unwrap();
        let gate = base.path().join("gate");
        std::fs::write(&gate, "").unwrap();
        let nothing = Profile {
            text: String::new(),
            params: Vec::new(),
        };
        let developer = Path::new("/developer/bin");
        for developer in [None, Some(developer)] {
            let line = prefix(&nothing, &gate, Path::new("/own/tmp"), developer);
            let started = || {
                let out = std::process::Command::new(&line[0])
                    .args(&line[1..])
                    .args([
                        "/bin/sh",
                        "-c",
                        "echo \"$TMPDIR $CLAUDE_CODE_TMPDIR $PATH\"",
                    ])
                    .env_clear()
                    .env("PATH", "/bin")
                    .output()
                    .unwrap();
                (
                    out.status.code(),
                    String::from_utf8(out.stdout).unwrap().trim().to_owned(),
                )
            };
            let path = match developer {
                Some(_) => "/own/tmp/ /own/tmp/ /developer/bin:/bin",
                None => "/own/tmp/ /own/tmp/ /bin",
            };
            assert_eq!(started(), (Some(0), path.to_owned()));
            std::fs::remove_file(&gate).unwrap();
            assert_eq!(started(), (Some(125), String::new()));
            std::fs::write(&gate, "").unwrap();
        }
    }

    #[test]
    fn the_profile_alone_refuses_launchd_with_the_bootstrap_port_kept() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let mut spec = spec_in(&base);
        let programs = base.join("programs");
        std::fs::create_dir_all(&programs).unwrap();
        let source = programs.join("probe.c");
        std::fs::write(&source, include_str!("../tests/ports_probe.c")).unwrap();
        let probe = programs.join("probe");
        let built = std::process::Command::new("cc")
            .arg("-o")
            .args([&probe, &source])
            .status()
            .unwrap();
        assert!(built.success());
        spec.programs = vec![programs];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(
            &spec,
            &layout,
            Path::new("/usr/bin/true"),
            &marks_in(&spec.dir),
            &NO_NET,
        );
        let name = "com.apple.system.notification_center";
        let said = |command: &mut std::process::Command, what: &str| {
            let out = command.args([what, name]).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let asked = |sandboxed: bool, what: &str| {
            if !sandboxed {
                return said(&mut std::process::Command::new(&probe), what);
            }
            let mut command = std::process::Command::new(SANDBOX_EXEC);
            command
                .args(["-p", &made.text])
                .args(made.defined())
                .args(["-D", "MARK=/dev/null"])
                .arg(&probe);
            said(&mut command, what)
        };
        assert!(asked(false, "launchd").contains(&format!("{name} found")));
        let inside = asked(true, "launchd");
        assert!(inside.starts_with("bootstrap some"), "{inside}");
        assert!(inside.contains(&format!("{name} refused")), "{inside}");
        assert!(asked(true, "serve").starts_with("unserved"));
    }

    #[test]
    fn metadata_is_allowed_on_the_ancestors_of_what_is_shown_only() {
        let shown = [PathBuf::from("/a/b/c"), PathBuf::from("/a/d")];
        assert_eq!(
            ancestors(&shown),
            ["/", "/a", "/a/b"].map(PathBuf::from).to_vec()
        );
    }
}
