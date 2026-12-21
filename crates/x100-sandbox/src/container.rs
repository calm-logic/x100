use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::process::Command;

use crate::{
    Access, Backend, CommandLine, Enter, Error, Layout, Mount, Sandbox, SandboxSpec, Source, io,
    mounts, sandbox_env,
};

pub(crate) const IMAGE: &str = "x100-sandbox-base:1";

const DOCKERFILE: &str = "FROM ubuntu:22.04\n\
RUN apt-get update \\\n \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \\\n \
    git ca-certificates build-essential pkg-config curl \\\n \
 && rm -rf /var/lib/apt/lists/*\n";

const RUNTIME_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "CONTAINER_HOST",
];

#[derive(Debug, Clone)]
pub struct Runtime {
    pub program: PathBuf,
    pub podman: bool,
}

impl Runtime {
    pub fn docker() -> Self {
        Self {
            program: PathBuf::from("docker"),
            podman: false,
        }
    }

    pub fn podman() -> Self {
        Self {
            program: PathBuf::from("podman"),
            podman: true,
        }
    }

    fn env() -> Vec<(String, String)> {
        RUNTIME_ENV
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_owned(), v)))
            .collect()
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.env_clear().envs(Self::env());
        c
    }
}

#[derive(Debug, Clone)]
pub struct Container {
    pub runtime: Runtime,
    pub image: String,
    pub helper: PathBuf,
}

impl Container {
    pub fn new(runtime: Runtime, helper: impl Into<PathBuf>) -> Self {
        Self {
            runtime,
            image: IMAGE.to_owned(),
            helper: helper.into(),
        }
    }

    pub async fn ensure_image(&self) -> Result<(), Error> {
        let have = self
            .runtime
            .command()
            .args(["image", "inspect", &self.image])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(io("asking the runtime for the image"))?;
        if have.success() {
            return Ok(());
        }
        let mut build = self
            .runtime
            .command()
            .args(["build", "-q", "-t", &self.image, "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io("building the base image"))?;
        if let Some(mut stdin) = build.stdin.take() {
            use tokio::io::AsyncWriteExt;
            stdin
                .write_all(DOCKERFILE.as_bytes())
                .await
                .map_err(io("writing the Dockerfile"))?;
        }
        let out = build
            .wait_with_output()
            .await
            .map_err(io("building the base image"))?;
        if !out.status.success() {
            return Err(Error::Spec(format!(
                "building {} failed: {}",
                self.image,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(())
    }
}

impl Container {
    pub async fn kill_leftovers(&self, prefix: &str) -> Result<usize, Error> {
        let out = self
            .runtime
            .command()
            .args(["ps", "-q", "--filter"])
            .arg(format!("name=^x100-sandbox-{prefix}"))
            .stderr(Stdio::null())
            .output()
            .await
            .map_err(io("listing containers"))?;
        let ids: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        if !ids.is_empty() {
            self.runtime
                .command()
                .arg("kill")
                .args(&ids)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map_err(io("killing leftover containers"))?;
        }
        Ok(ids.len())
    }
}

#[async_trait]
impl Backend for Container {
    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error> {
        crate::only_mounts(&spec)?;
        let layout = Layout::make(&spec)?;
        let env_dir = spec.dir.join("env");
        std::fs::create_dir_all(&env_dir).map_err(io("making the environment directory"))?;
        let name = format!("x100-sandbox-{}", spec.name);
        let helper = self.helper.display().to_string();
        let mut args: Vec<String> = [
            "run",
            "-i",
            "--rm",
            "--read-only",
            "--name",
            &name,
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--hostname",
            "x100",
            "--user",
        ]
        .map(String::from)
        .into();
        args.push(format!(
            "{}:{}",
            nix::unistd::getuid(),
            nix::unistd::getgid()
        ));
        if !spec.network {
            args.extend(["--network".into(), "none".into()]);
        }
        if self.runtime.podman {
            args.push("--userns=keep-id".into());
        }
        args.extend(["--workdir".into(), spec.worktree.display().to_string()]);
        args.extend(bind(&layout.tmp, Path::new("/tmp"), Access::ReadWrite)?);
        let inner: Vec<Mount> = std::iter::once(Mount::read_only(&self.helper))
            .chain(mounts(&spec, &layout))
            .collect();
        for m in &inner {
            let dir = m.from().unwrap_or(&m.path).is_dir();
            make_mount_point(&layout.tmp, &m.path, dir)?;
            match &m.source {
                Source::Same | Source::Named | Source::Prefix => {
                    args.extend(bind(&m.path, &m.path, m.access)?)
                }
                Source::Host(from) => args.extend(bind(from, &m.path, m.access)?),
                Source::Nothing if m.path.is_dir() => args.extend([
                    "--mount".into(),
                    format!("type=tmpfs,target={},tmpfs-mode=0555", no_comma(&m.path)?),
                ]),
                Source::Nothing => {
                    args.extend(bind(Path::new("/dev/null"), &m.path, Access::ReadOnly)?)
                }
            }
        }
        args.extend([self.image.clone(), helper.clone(), "tunnel".into()]);
        let anchor = self
            .runtime
            .command()
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(io("starting the container"))?;
        let mut prefix: Vec<String> = vec![
            "exec".into(),
            "--runtime".into(),
            self.runtime.program.display().to_string(),
            "--name".into(),
            name.clone(),
            "--helper".into(),
            helper,
            "--env-dir".into(),
            env_dir.display().to_string(),
            "--cwd".into(),
            spec.worktree.display().to_string(),
        ];
        for (k, v) in sandbox_env() {
            prefix.extend(["--set".into(), format!("{k}={v}")]);
        }
        for (k, v) in Runtime::env() {
            prefix.extend(["--runtime-env".into(), format!("{k}={v}")]);
        }
        prefix.push("--".into());
        let enter = Enterer {
            helper: self.helper.clone(),
            prefix,
            runtime: self.runtime.clone(),
            name,
        };
        Sandbox::assemble(
            spec,
            layout,
            Arc::new(enter),
            anchor,
            Duration::from_secs(60),
            None,
        )
        .await
    }
}

fn make_mount_point(tmp: &Path, path: &Path, dir: bool) -> Result<(), Error> {
    let Ok(inside) = path.strip_prefix("/tmp") else {
        return Ok(());
    };
    if inside.as_os_str().is_empty() {
        return Ok(());
    }
    let point = tmp.join(inside);
    let made = if dir {
        std::fs::create_dir_all(&point)
    } else {
        point
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&point)
                    .map(drop)
            })
    };
    made.map_err(io("making a mount point in the sandbox's /tmp"))
}

fn no_comma(path: &Path) -> Result<String, Error> {
    let path = path.display().to_string();
    if path.contains(',') {
        return Err(Error::Spec(format!("{path}: a comma cannot be mounted")));
    }
    Ok(path)
}

fn bind(from: &Path, to: &Path, access: Access) -> Result<[String; 2], Error> {
    let (from, to) = (no_comma(from)?, no_comma(to)?);
    let ro = match access {
        Access::ReadOnly => ",readonly",
        Access::ReadWrite => "",
    };
    Ok([
        "--mount".into(),
        format!("type=bind,source={from},target={to}{ro}"),
    ])
}

struct Enterer {
    helper: PathBuf,
    prefix: Vec<String>,
    runtime: Runtime,
    name: String,
}

impl Enter for Enterer {
    fn command(&self, line: CommandLine) -> CommandLine {
        let mut args: Vec<std::ffi::OsString> = self.prefix.iter().map(Into::into).collect();
        args.push(line.program.into_os_string());
        args.extend(line.args);
        CommandLine {
            program: self.helper.clone(),
            args,
        }
    }

    fn teardown(&self) -> Option<std::process::Command> {
        let mut c = std::process::Command::new(&self.runtime.program);
        c.env_clear()
            .envs(Runtime::env())
            .args(["kill", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Some(c)
    }

    fn stop_grace(&self) -> Duration {
        crate::helper::STOP_TAKES.saturating_add(Duration::from_secs(1))
    }
}
