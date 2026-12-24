#![allow(dead_code)]

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::OnceCell;
use x100_sandbox::{Bubblewrap, CommandLine, Container, Runtime, Sandbox, SandboxSpec};

pub const HELPER: &str = env!("CARGO_BIN_EXE_x100-sandbox");

#[macro_export]
macro_rules! on_both {
    ($($name:ident),* $(,)?) => {
        mod bubblewrap {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn $name() {
                    if $crate::common::unusable("bubblewrap", $crate::common::bubblewrap_works()) {
                        return;
                    }
                    super::$name(&$crate::common::bubblewrap()).await
                }
            )*
        }
        mod container {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn $name() {
                    if $crate::common::unusable("containers", $crate::common::containers_work()) {
                        return;
                    }
                    super::$name($crate::common::container().await).await
                }
            )*
        }
    };
}

#[macro_export]
macro_rules! on_seatbelt {
    ($($name:ident),* $(,)?) => {
        #[cfg(target_os = "macos")]
        mod seatbelt {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn $name() {
                    super::$name(&$crate::common::seatbelt()).await
                }
            )*
        }
    };
}

#[path = "available.rs"]
mod available;
#[allow(unused_imports)]
pub use available::{
    bubblewrap_works, containers_work, installed, missing, seatbelt_works, unusable,
};

#[cfg(target_os = "macos")]
pub fn seatbelt() -> x100_sandbox::Seatbelt {
    x100_sandbox::Seatbelt::new(HELPER)
}

pub fn bubblewrap() -> Bubblewrap {
    Bubblewrap::new(HELPER)
}

pub async fn container() -> &'static Container {
    static CONTAINER: OnceCell<Container> = OnceCell::const_new();
    CONTAINER
        .get_or_init(|| async {
            let runtime = match std::env::var("X100_CONTAINER_RUNTIME").as_deref() {
                Ok("podman") => Runtime::podman(),
                _ => Runtime::docker(),
            };
            let c = Container::new(runtime, HELPER);
            let _claim = tokio::task::spawn_blocking(|| {
                let path = std::env::temp_dir().join("x100-sandbox-test-image.lock");
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(path)
                    .expect("open the image claim");
                file.lock().expect("lock the image claim");
                file
            })
            .await
            .expect("the image claim task finished");
            c.ensure_image().await.expect("the base image builds");
            c
        })
        .await
}

pub fn scratch() -> TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a scratch directory")
}

pub fn name(test: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "t{}-{}-{test}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn dir(path: PathBuf) -> PathBuf {
    std::fs::create_dir_all(&path).expect("a directory");
    path
}

pub fn spec(test: &str, base: &Path, worktree: &Path) -> SandboxSpec {
    let name = name(test);
    SandboxSpec {
        dir: base.join(format!("sandbox-{name}")),
        name,
        worktree: worktree.to_path_buf(),
        programs: Vec::new(),
        paths: Vec::new(),
        endpoints: Vec::new(),
        network: false,
    }
}

pub fn sh(script: &str) -> CommandLine {
    CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    }
}

#[cfg(not(target_os = "macos"))]
pub const DETACHED: &str = "setsid";

#[cfg(target_os = "macos")]
pub const DETACHED: &str =
    "perl -MPOSIX -e 'exit if getpgrp == $$ && fork; POSIX::setsid; exec @ARGV or die'";

pub fn beating(file: &str) -> String {
    format!("{DETACHED} sh -c 'while :; do echo x >> {file}; sleep 0.05; done'")
}

pub fn base_env(sandbox: &Sandbox) -> Vec<(String, String)> {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), sandbox.home().display().to_string()),
        ("LANG".into(), "C.UTF-8".into()),
    ]
}

pub fn spawn(sandbox: &Sandbox, script: &str, env: &[(String, String)]) -> tokio::process::Child {
    let line = sandbox.wrap().apply(sh(script));
    tokio::process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(sandbox.worktree())
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the wrapped command starts")
}

pub async fn run_env(sandbox: &Sandbox, script: &str, env: &[(String, String)]) -> Output {
    let child = spawn(sandbox, script, env);
    tokio::time::timeout(Duration::from_secs(90), child.wait_with_output())
        .await
        .expect("the command ends")
        .expect("the command's output")
}

pub async fn run(sandbox: &Sandbox, script: &str) -> Output {
    run_env(sandbox, script, &base_env(sandbox)).await
}

pub fn text(out: &Output) -> String {
    format!(
        "status {:?} signal {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        out.status.signal(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

pub async fn assert_stops<F: std::future::Future<Output = ()>>(path: &Path, stop: F) {
    let size = || std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    grows(path).await;
    stop.await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = size();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(size(), after, "{} still grows", path.display());
}

pub async fn grows(path: &Path) {
    for _ in 0..300 {
        if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never grew", path.display());
}

pub fn node() -> Option<(Vec<PathBuf>, PathBuf)> {
    let found = installed("node")?;
    let bin = found.parent()?.to_path_buf();
    Some((x100_sandbox::program_paths(&found), bin))
}

pub fn program_paths(program: &str) -> Option<Vec<PathBuf>> {
    let found = installed(program)?;
    Some(x100_sandbox::program_paths(&found))
}
