//! What differs between platforms in finding the daemon. Linux and macOS reach its socket; Windows
//! reaches a daemon inside WSL through the relay. Paths given to an interface's `--socket` and
//! `--daemon` are always paths on the daemon's machine, so on Windows they are paths inside WSL.

use std::path::PathBuf;

use crate::transport::Transport;

/// Without a socket the default one is used, and an `x100d` beside the running program is started
/// if nothing answers there. With one, a daemon is started only if `daemon` names one, with the
/// socket's directory as its data directory.
#[cfg(unix)]
pub(crate) fn transport(
    socket: Option<PathBuf>,
    daemon: Option<PathBuf>,
) -> Result<Transport, String> {
    use crate::transport::Launch;
    let launch = match socket {
        None => daemon
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                Some(exe.parent()?.join("x100d")).filter(|p| p.exists())
            })
            .map(|program| Launch {
                program,
                args: Vec::new(),
            }),
        Some(ref socket) => daemon.zip(socket.parent()).map(|(program, dir)| Launch {
            program,
            args: vec!["--data-dir".into(), dir.into()],
        }),
    };
    let path = socket
        .or_else(|| Some(data_dir()?.join("x100d.sock")))
        .ok_or("no socket: pass --socket, or set X100_DATA_DIR or HOME")?;
    Ok(Transport::Socket { path, launch })
}

/// The relay inside WSL, which starts the daemon there if nothing answers. A socket names the
/// daemon's data directory, as it does on the other platforms. `X100_WSL_USER` names the WSL user
/// to run it as, where WSL's default user is not the builder's own.
#[cfg(windows)]
pub(crate) fn transport(
    socket: Option<PathBuf>,
    daemon: Option<PathBuf>,
) -> Result<Transport, String> {
    let data_dir = match socket {
        None => None,
        Some(socket) => Some(
            socket
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .ok_or("--socket needs the socket's full path inside WSL")?
                .to_path_buf(),
        ),
    };
    let user = std::env::var_os("X100_WSL_USER");
    Ok(Transport::Relay(crate::transport::wsl_relay(
        user, daemon, data_dir,
    )))
}

/// `$X100_DATA_DIR`, or `x100` under `$XDG_DATA_HOME` or `~/.local/share`: the data directory of a
/// daemon started without one of its own, and where an interface keeps its own files.
#[cfg(unix)]
pub(crate) fn data_dir() -> Option<PathBuf> {
    std::env::var_os("X100_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let base = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))
                })?;
            Some(base.join("x100"))
        })
}

/// `%LOCALAPPDATA%\x100`: where an interface keeps its own files. The daemon's data is inside WSL.
#[cfg(windows)]
pub(crate) fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("x100"))
}

#[cfg(test)]
mod tests {
    use crate::{Launch, Options, Transport};

    /// The same flags reach the daemon each platform's own way.
    #[test]
    fn the_transport_is_the_platforms_own() {
        let options = Options::from_flags(
            "test",
            Some("/home/ada/x100-data/x100d.sock".into()),
            Some("/home/ada/bin/x100d".into()),
        )
        .unwrap();
        #[cfg(unix)]
        let expected = Transport::Socket {
            path: "/home/ada/x100-data/x100d.sock".into(),
            launch: Some(Launch {
                program: "/home/ada/bin/x100d".into(),
                args: vec!["--data-dir".into(), "/home/ada/x100-data".into()],
            }),
        };
        #[cfg(windows)]
        assert!(
            std::env::var_os("X100_WSL_USER").is_none(),
            "the test sets no user"
        );
        #[cfg(windows)]
        let expected = Transport::Relay(Launch {
            program: "wsl.exe".into(),
            args: [
                "-e",
                "/home/ada/bin/x100d",
                "relay",
                "--data-dir",
                "/home/ada/x100-data",
            ]
            .map(Into::into)
            .to_vec(),
        });
        assert_eq!(options.transport, expected);
    }
}
