//! The bubblewrap backend, for Linux and WSL.
//!
//! The sandbox is anchored by one process that `unshare` starts in new user, network, process and
//! mount namespaces: the helper's tunnel, as process 1 of the sandbox's process namespace, with
//! only loopback for a network. Each command enters those namespaces with `nsenter` and runs
//! under a fresh `bwrap` that builds its view of the files and gives it a process namespace of
//! its own inside the sandbox's. So commands share the sandbox's loopback (a server one starts is
//! reachable from the next) but stopping one ends everything it started, and killing the anchor
//! ends every process in the sandbox.
//!
//! Why `unshare` and not `bwrap` for the anchor: unprivileged bwrap 0.6 creates its network
//! namespace under an intermediate user namespace that no process stays in, so nothing could
//! join it later. `unshare` creates them all under one user namespace that the anchor stays in.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::process::Command;

use crate::{
    Access, Backend, CommandLine, Enter, Error, Layout, Sandbox, SandboxSpec, io, mounts,
    sandbox_env,
};

/// Runs sandboxes with bubblewrap. Needs `bwrap`, `unshare`, `nsenter` and `ip` on the host, and
/// unprivileged user namespaces.
#[derive(Debug, Clone)]
pub struct Bubblewrap {
    /// The `x100-sandbox` helper program.
    pub helper: PathBuf,
}

impl Bubblewrap {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        Self {
            helper: helper.into(),
        }
    }
}

/// The host's top-level directories that are part of the system, each bound read-only, or made
/// the same link where the host has a link (`/bin` to `usr/bin` on a merged-usr system).
const SYSTEM: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc",
];

/// How many user namespaces each command's `bwrap` makes: given `--uid`, one to be root in and
/// one that maps the builder back.
const BWRAP_NAMESPACES: u32 = 2;

/// The host programs each command is started with.
struct Tools {
    nsenter: String,
    bwrap: String,
    unshare: String,
}

/// A fixed search path for the anchor, which starts from an empty environment.
const ANCHOR_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

#[async_trait]
impl Backend for Bubblewrap {
    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error> {
        let layout = Layout::make(&spec)?;
        let tools = Tools {
            nsenter: find("nsenter")?,
            bwrap: find("bwrap")?,
            unshare: find("unshare")?,
        };
        let mut unshare = vec!["--user", "--map-root-user"];
        if !spec.network {
            unshare.push("--net");
        }
        unshare.extend([
            "--pid",
            "--mount",
            "--mount-proc",
            "--fork",
            "--kill-child",
            "--",
            "/bin/sh",
            "-c",
        ]);
        // A new network namespace starts with loopback down; the host's is up already.
        let mut script = String::new();
        if !spec.network {
            script.push_str("ip link set lo up && ");
        }
        script.push_str("exec \"$0\" tunnel");
        unshare.push(&script);
        let anchor = Command::new("unshare")
            .args(unshare)
            .arg(&self.helper)
            .env_clear()
            .env("PATH", ANCHOR_PATH)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(io("starting unshare"))?;
        let pid = anchor.id().unwrap_or_default();
        let enter = Enterer {
            prefix: prefix(pid, tools, &spec, &layout),
        };
        Sandbox::assemble(
            spec,
            layout,
            Arc::new(enter),
            anchor,
            Duration::from_secs(10),
        )
        .await
    }
}

struct Enterer {
    /// Everything before the command itself.
    prefix: Vec<String>,
}

impl Enter for Enterer {
    fn command(&self, line: CommandLine) -> CommandLine {
        let mut args: Vec<std::ffi::OsString> = self.prefix[1..].iter().map(Into::into).collect();
        args.push(line.program.into_os_string());
        args.extend(line.args);
        CommandLine {
            program: PathBuf::from(&self.prefix[0]),
            args,
        }
    }

    fn teardown(&self) -> Option<std::process::Command> {
        None
    }
}

/// A program on the daemon's search path, so a command started with no `PATH` still runs.
pub(crate) fn find(program: &str) -> Result<String, Error> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(program))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
        .ok_or_else(|| Error::Spec(format!("`{program}` is not on the search path")))
}

fn prefix(anchor: u32, tools: Tools, spec: &SandboxSpec, layout: &Layout) -> Vec<String> {
    let Tools {
        nsenter,
        bwrap,
        unshare,
    } = tools;
    let ns = |flag: &str, file: &str| format!("--{flag}=/proc/{anchor}/ns/{file}");
    let mut a: Vec<String> = vec![
        nsenter,
        "--preserve-credentials".into(),
        ns("user", "user"),
        ns("mount", "mnt"),
    ];
    // With the machine's network the anchor stayed in the host's namespace, which a user
    // namespace may not enter.
    if !spec.network {
        a.push(ns("net", "net"));
    }
    a.extend([
        // The anchor's children, not the anchor itself, are in the sandbox's process namespace.
        format!("--pid=/proc/{anchor}/ns/pid_for_children"),
        "--".into(),
    ]);
    // Without nesting, each command's `bwrap` starts in a user namespace of the command's own
    // whose `max_user_namespaces` allows just what that `bwrap` makes. The kernel counts every
    // level below a namespace against its limit, so the command can make no user namespace, and
    // no sandbox, of its own. A namespace of the command's own, not the anchor's, since the kernel
    // frees an ended command's namespaces only later, which would count against the next.
    if !spec.nested {
        a.extend([
            unshare,
            "--user".into(),
            "--map-root-user".into(),
            "--".into(),
            "/bin/sh".into(),
            "-c".into(),
            format!("echo {BWRAP_NAMESPACES} > /proc/sys/user/max_user_namespaces && exec \"$@\""),
            "sh".into(),
        ]);
    }
    a.extend([
        bwrap,
        // The anchor's user namespace maps the builder to root; this one maps them back, with no
        // capabilities, so nothing inside can change its own mounts.
        "--unshare-user".into(),
        "--uid".into(),
        nix::unistd::getuid().to_string(),
        "--gid".into(),
        nix::unistd::getgid().to_string(),
        "--cap-drop".into(),
        "ALL".into(),
        "--unshare-pid".into(),
        "--unshare-ipc".into(),
        "--unshare-uts".into(),
        "--unshare-cgroup-try".into(),
        "--hostname".into(),
        "x100".into(),
        "--die-with-parent".into(),
    ]);
    for dir in SYSTEM {
        let path = Path::new(dir);
        match std::fs::read_link(path) {
            Ok(target) => a.extend([
                "--symlink".into(),
                target.display().to_string(),
                (*dir).into(),
            ]),
            Err(_) if path.is_dir() => a.extend(["--ro-bind".into(), (*dir).into(), (*dir).into()]),
            Err(_) => {}
        }
    }
    a.extend(["--proc", "/proc", "--dev", "/dev"].map(String::from));
    a.extend([
        "--bind".into(),
        layout.tmp.display().to_string(),
        "/tmp".into(),
    ]);
    let all = mounts(spec, layout);
    for m in &all {
        // Keep read-only symlinks (such as ~/.local/bin/codex -> .../releases/.../bin/codex) as
        // symlinks when their canonical target is mounted too, so programs that resolve sibling
        // helpers next to /proc/self/exe (like codex-code-mode-host) find them inside the
        // sandbox. Skip when a parent directory of the link is already mounted, since bwrap
        // cannot place a symlink inside a read-only bind mount.
        if m.access == Access::ReadOnly
            && m.path
                .symlink_metadata()
                .is_ok_and(|md| md.file_type().is_symlink())
            && let Ok(real) = m.path.canonicalize()
            && all
                .iter()
                .any(|other| other.path != m.path && real.starts_with(&other.path))
            && !all.iter().any(|other| {
                other.path != m.path && other.path.is_dir() && m.path.starts_with(&other.path)
            })
        {
            a.extend([
                "--symlink".into(),
                real.display().to_string(),
                m.path.display().to_string(),
            ]);
            continue;
        }
        let flag = match m.access {
            Access::ReadOnly => "--ro-bind",
            Access::ReadWrite => "--bind",
        };
        let p = m.path.display().to_string();
        a.extend([flag.into(), p.clone(), p]);
    }
    // The skeleton bubblewrap built to hold the mounts is the sandbox's own, but nothing should
    // be written there either.
    a.extend(["--remount-ro".into(), "/".into()]);
    for (k, v) in sandbox_env() {
        a.extend(["--setenv".into(), k, v]);
    }
    a.extend([
        "--chdir".into(),
        spec.worktree.display().to_string(),
        "--".into(),
    ]);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_program_symlink_stays_a_symlink_when_its_target_dir_is_mounted() {
        let base = tempfile::tempdir().unwrap();
        let release_bin = base.path().join("releases/0.171.0/bin");
        let local_bin = base.path().join(".local/bin");
        let work = base.path().join("work");
        let sb_dir = base.path().join("sb");
        for d in [&release_bin, &local_bin, &work, &sb_dir] {
            std::fs::create_dir_all(d).unwrap();
        }
        let real_bin = release_bin.join("codex");
        std::fs::write(&real_bin, b"").unwrap();
        std::fs::write(release_bin.join("codex-code-mode-host"), b"").unwrap();
        let link = local_bin.join("codex");
        std::os::unix::fs::symlink(&real_bin, &link).unwrap();

        let spec = SandboxSpec {
            name: "symlink-test".into(),
            dir: sb_dir,
            worktree: work,
            programs: crate::program_paths(&link),
            paths: Vec::new(),
            endpoints: Vec::new(),
            network: false,
            nested: true,
        };
        let layout = Layout::make(&spec).unwrap();
        let tools = Tools {
            nsenter: "nsenter".into(),
            bwrap: "bwrap".into(),
            unshare: "unshare".into(),
        };
        let args = prefix(1, tools, &spec, &layout);
        let canonical = real_bin.canonicalize().unwrap().display().to_string();
        let link_str = link.display().to_string();
        let has_symlink = args
            .windows(3)
            .any(|w| w[0] == "--symlink" && w[1] == canonical && w[2] == link_str);
        assert!(
            has_symlink,
            "expected --symlink {canonical} {link_str} in {args:?}"
        );
        let has_ro_bind_of_link = args
            .windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == link_str && w[2] == link_str);
        assert!(
            !has_ro_bind_of_link,
            "must not dereference symlink via --ro-bind: {args:?}"
        );
    }
}
