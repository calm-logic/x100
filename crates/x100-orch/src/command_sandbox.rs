use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use x100_core::git::CommitId;
use x100_core::review::LOG_BYTES;

use crate::processes::ProcessRegistry;

const OUTPUT_MAX: usize = 1 << 20;

pub(crate) fn export(
    project: &Path,
    work: &Path,
    out: &Path,
    rev: &str,
) -> Result<CommitId, String> {
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(out).map_err(|e| format!("could not make {}: {e}", out.display()))?;
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        c.arg("-C")
            .arg(project)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        c
    };
    let spec = format!("{rev}^{{commit}}");
    let head = git(&["rev-parse", "--verify", "--end-of-options", &spec])
        .output()
        .map_err(|e| format!("git could not run: {e}"))?;
    if !head.status.success() {
        return Err(format!("there is no commit {rev} to copy out"));
    }
    let commit = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    let mut archive = git(&["archive", "--format=tar", &commit])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("git archive could not start: {e}"))?;
    let tar = std::process::Command::new("tar")
        .arg("-x")
        .arg("-f")
        .arg("-")
        .arg("-C")
        .arg(out)
        .stdin(archive.stdout.take().expect("piped"))
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("tar could not start: {e}"))?;
    let archived = archive
        .wait()
        .map_err(|e| format!("git archive failed: {e}"))?;
    if !archived.success() || !tar.status.success() {
        return Err(format!(
            "main could not be copied out: {}",
            String::from_utf8_lossy(&tar.stderr).trim()
        ));
    }
    Ok(CommitId(commit))
}

pub(crate) struct Group<'a> {
    pid: Option<u32>,
    registry: &'a ProcessRegistry,
    owner: &'a str,
}

impl Group<'_> {
    fn kill(&mut self) {
        if let Some(pid) = self.pid.take() {
            let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
        }
        let _ = self.registry.forget_named(self.owner);
    }
}

impl Drop for Group<'_> {
    fn drop(&mut self) {
        self.kill();
    }
}

pub(crate) fn inside(checkout: &Path, dir: &Path) -> Result<PathBuf, String> {
    let root = checkout
        .canonicalize()
        .map_err(|e| format!("the copy of main cannot be read: {e}"))?;
    let resolved = root
        .join(dir)
        .canonicalize()
        .map_err(|_| format!("main has no directory {} to run in", dir.display()))?;
    if !resolved.starts_with(&root) {
        return Err(format!(
            "the directory {} leads out of main through a link",
            dir.display()
        ));
    }
    if !resolved.is_dir() {
        return Err(format!("{} in main is not a directory", dir.display()));
    }
    Ok(resolved)
}

pub(crate) struct Contained<'a> {
    pub command_box: &'a crate::sandbox::CommandBox,
    pub command: &'a str,
    pub dir: &'a Path,
    pub tmp: &'a Path,
    pub env: &'a [(&'a str, &'a std::ffi::OsStr)],
    pub vars: Vec<(String, String)>,
    pub limit: Duration,
    pub registry: &'a Arc<ProcessRegistry>,
    pub owner: &'a str,
    pub log: Option<&'a Path>,
}

pub(crate) enum Ran {
    Exited {
        status: Option<std::process::ExitStatus>,
        output: Vec<u8>,
    },
    TimedOut {
        output: Vec<u8>,
    },
}

pub(crate) async fn in_sandbox(c: Contained<'_>) -> Result<Ran, String> {
    let asked = x100_harness::CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), c.command.to_owned().into()],
    };
    let line = c.command_box.wrap.apply(asked.with_vars(&c.vars));
    let mut cmd = tokio::process::Command::new(&line.program);
    cmd.args(&line.args);
    if !c.command_box.contained() {
        cmd.env("TMPDIR", c.tmp);
    }
    std::fs::create_dir_all(&c.command_box.home)
        .map_err(|e| format!("could not make {}: {e}", c.command_box.home.display()))?;
    cmd.current_dir(c.dir)
        .env_clear()
        .envs(
            ["PATH", "USER", "LANG", "LC_ALL"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k, v))),
        )
        .env("HOME", &c.command_box.home)
        .envs(c.command_box.build_env.iter().map(|(k, v)| (k, v)))
        .envs(c.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = {
        let _starting = x100_core::starting::lasting();
        cmd.spawn()
            .map_err(|e| format!("the command could not start: {e}"))?
    };
    let mut group = Group {
        pid: child.id(),
        registry: c.registry,
        owner: c.owner,
    };
    if let Some(pid) = group.pid
        && let Err(e) = c.registry.record_named(c.owner, pid)
    {
        eprintln!("x100: could not write down {}'s process: {e}", c.owner);
    }
    let mut log = match c.log {
        Some(path) => Some(Log::create(path).await?),
        None => None,
    };
    let mut stdout = child.stdout.take().expect("piped");
    let mut reader = tokio::spawn(async move {
        let mut kept: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Some(log) = &mut log {
                        log.write(&buf[..n]).await;
                    }
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > OUTPUT_MAX {
                        kept.drain(..kept.len() - OUTPUT_MAX);
                    }
                }
            }
        }
        if let Some(log) = log {
            log.finish().await;
        }
        kept
    });
    let waited = tokio::time::timeout(c.limit, child.wait()).await;
    group.kill();
    let Ok(status) = waited else {
        let output = match tokio::time::timeout(Duration::from_secs(5), &mut reader).await {
            Ok(kept) => kept.unwrap_or_default(),
            Err(_) => {
                reader.abort();
                Vec::new()
            }
        };
        return Ok(Ran::TimedOut { output });
    };
    let output = reader.await.unwrap_or_default();
    Ok(Ran::Exited {
        status: status.ok(),
        output,
    })
}

struct Log {
    file: tokio::fs::File,
    written: u64,
}

impl Log {
    async fn create(path: &Path) -> Result<Log, String> {
        let file = tokio::fs::File::create(path)
            .await
            .map_err(|e| format!("could not make {}: {e}", path.display()))?;
        Ok(Log { file, written: 0 })
    }

    async fn write(&mut self, bytes: &[u8]) {
        let room = LOG_BYTES.saturating_sub(self.written);
        if room == 0 {
            return;
        }
        let take = bytes.len().min(usize::try_from(room).unwrap_or(usize::MAX));
        self.written += take as u64;
        let mut ok = self.file.write_all(&bytes[..take]).await.is_ok();
        if self.written == LOG_BYTES {
            let note = format!(
                "\n[x100 kept the first {} MiB of this output; its end is in the check's record]\n",
                LOG_BYTES >> 20
            );
            ok &= self.file.write_all(note.as_bytes()).await.is_ok();
        }
        if !ok {
            self.written = LOG_BYTES;
        }
    }

    async fn finish(mut self) {
        let _ = self.file.flush().await;
    }
}

pub(crate) use x100_store::short_id as short;
