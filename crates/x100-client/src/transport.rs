//! How a client reaches the daemon. On Linux and macOS it is the daemon's Unix socket. A Windows
//! process cannot reach a socket inside WSL, so there the client starts `x100d relay` inside WSL and
//! speaks the same protocol over the relay's standard input and output.

use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::process::{Child, ChildStderr};

/// A program to start, with its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// The daemon's socket, and how to start the daemon when nothing answers there. The daemon
    /// outlives the client that started it.
    #[cfg(unix)]
    Socket {
        path: PathBuf,
        launch: Option<Launch>,
    },
    /// A program whose standard input and output are the connection: `x100d relay`, which reaches
    /// the socket and starts the daemon itself when nothing answers. The relay ends with the
    /// connection.
    Relay(Launch),
}

/// How a Windows client starts the relay: `wsl.exe` runs `x100d relay` in the default
/// distribution, as `user` or else as WSL's default user. `daemon` is the path of `x100d` inside
/// WSL; without it a login shell finds `x100d` on the `PATH` its profile sets, which is where
/// `cargo install` puts it. `data_dir`, a path inside WSL, is the daemon's data directory when it
/// is not the default one.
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
        // `-e` runs the program without a shell, so nothing the profile sets is on the `PATH`.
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

/// One open connection, either way.
pub(crate) struct Connection {
    pub read: Reader,
    pub write: Writer,
    pub relay: Option<Relay>,
}

/// The relay's process, stopped when this is dropped, and what it says on its error output.
pub(crate) struct Relay {
    _child: Child,
    stderr: ChildStderr,
}

impl Transport {
    /// One attempt to connect. An error of kind `NotFound` or `ConnectionRefused` means nothing
    /// answered, and trying again may help.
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
                // Without a console of its own, `wsl.exe` neither opens a window beside the app
                // nor changes the terminal interface's console.
                #[cfg(windows)]
                command.creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */);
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

    /// Whether this transport can start a replacement daemon if the current one shuts down.
    pub(crate) fn can_restart(&self) -> bool {
        match self {
            #[cfg(unix)]
            Transport::Socket { launch, .. } => launch.is_some(),
            Transport::Relay(_) => true,
        }
    }

    /// Starts the daemon, if this client was told how, after nothing answered. A relay starts it
    /// itself, so here it is `None`.
    pub(crate) fn start_daemon(&self) -> Option<Result<Child, String>> {
        match self {
            // A process group of its own, so the client's Ctrl-C and exit leave it be.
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
    /// Why the relay could not reach the daemon, in its own words, once its output has ended.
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
