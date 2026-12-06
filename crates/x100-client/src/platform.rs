use std::path::PathBuf;

use crate::transport::Transport;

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

#[cfg(windows)]
pub(crate) fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("x100"))
}

#[cfg(test)]
mod tests {
    use crate::{Launch, Options, Transport};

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
