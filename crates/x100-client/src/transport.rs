use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::process::{Child, ChildStderr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    #[cfg(unix)]
    Socket {
        path: PathBuf,
        launch: Option<Launch>,
    },
    Relay(Launch),
}

pub fn wsl_relay(
    user: Option<OsString>,
    daemon: Option<PathBuf>,
    data_dir: Option<PathBuf>,
) -> Launch {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(user) = user {
        args.extend(["-u".into(), user]);
    }
    args.push("-e".into());
    match daemon {
        Some(daemon) => args.extend([daemon.into(), "relay".into()]),
        None => args.extend(["sh", "-lc", "exec x100d relay \"$@\"", "x100d"].map(OsString::from)),
    }
    if let Some(dir) = data_dir {
        args.extend(["--data-dir".into(), dir.into()]);
    }
    Launch {
        program: "wsl.exe".into(),
        args,
    }
}

pub(crate) type Reader = Pin<Box<dyn AsyncRead + Send>>;
pub(crate) type Writer = Pin<Box<dyn AsyncWrite + Send>>;

pub(crate) struct Connection {
    pub read: Reader,
    pub write: Writer,
    pub relay: Option<Relay>,
}

pub(crate) struct Relay {
    _child: Child,
    stderr: ChildStderr,
}

impl Transport {
    pub(crate) async fn open(&self) -> std::io::Result<Connection> {
        match self {
            #[cfg(unix)]
            Transport::Socket { path, .. } => {
                let (read, write) = tokio::net::UnixStream::connect(path).await?.into_split();
                Ok(Connection {
                    read: Box::pin(read),
                    write: Box::pin(write),
                    relay: None,
                })
            }
            Transport::Relay(launch) => {
                let mut command = tokio::process::Command::new(&launch.program);
                command
                    .args(&launch.args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                #[cfg(windows)]
                command.creation_flags(0x0800_0000);
                let mut child = command.spawn().map_err(|e| {
                    std::io::Error::new(
                        e.kind(),
                        format!("could not start {}: {e}", launch.program.display()),
                    )
                })?;
                let taken = (child.stdin.take(), child.stdout.take(), child.stderr.take());
                let (Some(stdin), Some(stdout), Some(stderr)) = taken else {
                    unreachable!("every stream was piped");
                };
                Ok(Connection {
                    read: Box::pin(stdout),
                    write: Box::pin(stdin),
                    relay: Some(Relay {
                        _child: child,
                        stderr,
                    }),
                })
            }
        }
    }

    pub(crate) fn can_restart(&self) -> bool {
        match self {
            #[cfg(unix)]
            Transport::Socket { launch, .. } => launch.is_some(),
            Transport::Relay(_) => true,
        }
    }

    pub(crate) fn start_daemon(&self) -> Option<Result<Child, String>> {
        match self {
            #[cfg(unix)]
            Transport::Socket {
                launch: Some(launch),
                ..
            } => Some(
                tokio::process::Command::new(&launch.program)
                    .args(&launch.args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .map_err(|e| format!("could not start {}: {e}", launch.program.display())),
            ),
            #[cfg(unix)]
            Transport::Socket { launch: None, .. } => None,
            Transport::Relay(_) => None,
        }
    }
}

impl Relay {
    pub(crate) async fn said(mut self) -> Option<String> {
        let mut said = String::new();
        let read = self.stderr.read_to_string(&mut said);
        let _ = tokio::time::timeout(Duration::from_secs(1), read).await;
        Some(said.trim().to_owned()).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(launch: &Launch) -> Vec<&str> {
        launch.args.iter().map(|a| a.to_str().unwrap()).collect()
    }

    #[test]
    fn a_named_daemon_is_run_inside_wsl_without_a_shell() {
        let launch = wsl_relay(
            Some("ada".into()),
            Some("/home/ada/x100/target/release/x100d".into()),
            Some("/home/ada/x100-data".into()),
        );
        assert_eq!(launch.program, PathBuf::from("wsl.exe"));
        assert_eq!(
            args(&launch),
            [
                "-u",
                "ada",
                "-e",
                "/home/ada/x100/target/release/x100d",
                "relay",
                "--data-dir",
                "/home/ada/x100-data"
            ]
        );
    }

    #[test]
    fn without_a_daemon_a_login_shell_finds_x100d() {
        let launch = wsl_relay(None, None, None);
        assert_eq!(
            args(&launch),
            ["-e", "sh", "-lc", "exec x100d relay \"$@\"", "x100d"]
        );
    }
}
