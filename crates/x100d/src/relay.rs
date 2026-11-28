//! `x100d relay [ARGS]`: a connection to the daemon that `x100d ARGS` runs, carried over standard
//! input and output. A Windows client cannot reach the daemon's Unix socket inside WSL, so it runs
//! this through `wsl.exe` and speaks the protocol over the relay's pipes. It opens no listener of
//! its own: whoever can run a program as the WSL user can already reach the socket.
//!
//! If nothing answers on the socket, the relay starts the daemon with the same arguments, as a
//! client on Linux does, and the daemon outlives it. The relay ends when either side closes.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::net::UnixStream;

use crate::Config;

/// How long the relay waits for a daemon it started to answer. The client bounds its own wait for
/// a first connection, so this only has to be longer.
const WAIT: Duration = Duration::from_secs(60);

pub async fn relay(args: Vec<OsString>) -> Result<(), String> {
    not_root()?;
    let config = Config::from_args(args.iter().cloned(), |k| std::env::var_os(k))?;
    let socket = reach(&config.socket_path(), &args).await?;
    let (mut from_daemon, mut to_daemon) = socket.into_split();
    let (mut stdin, mut stdout) = (tokio::io::stdin(), tokio::io::stdout());
    tokio::select! {
        _ = tokio::io::copy(&mut stdin, &mut to_daemon) => {}
        _ = tokio::io::copy(&mut from_daemon, &mut stdout) => {}
    }
    Ok(())
}

/// `wsl.exe` runs a program as WSL's default user, which on some machines is root. A daemon
/// started as root would keep its projects apart from the builder's own and run its agents as
/// root, so the relay refuses.
fn not_root() -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if std::fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0) {
        return Err(
            "running as root, which is WSL's default user here. Make your own user the \
                    default (`[user]` `default=NAME` in /etc/wsl.conf, then `wsl --shutdown`), \
                    or set X100_WSL_USER=NAME where the client runs"
                .into(),
        );
    }
    Ok(())
}

/// The daemon's socket, once something answers there.
async fn reach(socket: &Path, args: &[OsString]) -> Result<UnixStream, String> {
    let give_up = Instant::now() + WAIT;
    let mut started: Option<Instant> = None;
    let mut spawned: Option<std::process::Child> = None;
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return Ok(stream),
            Err(e) => {
                use std::io::ErrorKind::{ConnectionRefused, NotFound};
                if !matches!(e.kind(), NotFound | ConnectionRefused) {
                    return Err(format!("could not reach {}: {e}", socket.display()));
                }
                if Instant::now() > give_up {
                    return Err(format!("no daemon answered on {}: {e}", socket.display()));
                }
                // If an earlier spawn exited immediately (e.g. while an idle old daemon was still
                // finishing shutdown and releasing its lock), retry right away instead of waiting.
                if spawned
                    .as_mut()
                    .is_some_and(|c| c.try_wait().ok().flatten().is_some())
                {
                    started = None;
                    spawned = None;
                }
                // A daemon still opening its data directory has not made its socket yet.
                if started.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                    started = Some(Instant::now());
                    spawned = Some(start_daemon(args)?);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// This program as the daemon, in a process group of its own so that it outlives the relay.
fn start_daemon(args: &[OsString]) -> Result<std::process::Child, String> {
    let program = std::env::current_exe().map_err(|e| format!("could not find x100d: {e}"))?;
    std::process::Command::new(&program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", program.display()))
}
