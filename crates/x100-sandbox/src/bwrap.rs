use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::process::Command;

use crate::{
    Access, Backend, CommandLine, Enter, Error, Layout, Sandbox, SandboxSpec, Source, io, mounts,
    sandbox_env,
};

#[derive(Debug, Clone)]
pub struct Bubblewrap {
    pub helper: PathBuf,
}

impl Bubblewrap {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        Self {
            helper: helper.into(),
        }
    }
}

const SYSTEM: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc",
];

const ANCHOR_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

#[async_trait]
impl Backend for Bubblewrap {
    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error> {
        crate::only_mounts(&spec)?;
        let layout = Layout::make(&spec)?;
        let tools = (find("nsenter")?, find("bwrap")?);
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
        unshare.push(if spec.network {
            "exec \"$0\" tunnel"
        } else {
            "ip link set lo up && exec \"$0\" tunnel"
        });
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
            None,
        )
        .await
    }
}

struct Enterer {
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

pub(crate) fn find(program: &str) -> Result<String, Error> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(program))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
        .ok_or_else(|| Error::Spec(format!("`{program}` is not on the search path")))
}

fn prefix(
    anchor: u32,
    (nsenter, bwrap): (String, String),
    spec: &SandboxSpec,
    layout: &Layout,
) -> Vec<String> {
    let ns = |flag: &str, file: &str| format!("--{flag}=/proc/{anchor}/ns/{file}");
    let mut a: Vec<String> = vec![
        nsenter,
        "--preserve-credentials".into(),
        ns("user", "user"),
        ns("mount", "mnt"),
    ];
    if !spec.network {
        a.push(ns("net", "net"));
    }
    a.extend([
        format!("--pid=/proc/{anchor}/ns/pid_for_children"),
        "--".into(),
        bwrap,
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
        match &m.source {
            Source::Same | Source::Named | Source::Prefix => {}
            Source::Host(from) => {
                let flag = match m.access {
                    Access::ReadOnly => "--ro-bind",
                    Access::ReadWrite => "--bind",
                };
                a.extend([
                    flag.into(),
                    from.display().to_string(),
                    m.path.display().to_string(),
                ]);
                continue;
            }
            Source::Nothing => {
                let p = m.path.display().to_string();
                if m.path.is_dir() {
                    a.extend(["--tmpfs".into(), p.clone(), "--remount-ro".into(), p]);
                } else {
                    a.extend(["--ro-bind".into(), "/dev/null".into(), p]);
                }
                continue;
            }
        }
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
        };
        let layout = Layout::make(&spec).unwrap();
        let args = prefix(1, ("nsenter".into(), "bwrap".into()), &spec, &layout);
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
