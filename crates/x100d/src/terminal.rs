use std::ffi::OsString;
use std::io;
use std::process::ExitCode;

use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, setsid};
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};

fn has_a_terminal() -> bool {
    std::fs::File::open("/dev/tty").is_ok()
}

pub async fn left_behind(args: &[OsString]) -> io::Result<Option<ExitCode>> {
    if setsid().is_ok() || !has_a_terminal() {
        return Ok(None);
    }
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let mut closed = signal(SignalKind::hangup())?;
    let mut daemon = Command::new(std::env::current_exe()?).args(args).spawn()?;
    let pid = daemon.id().and_then(|id| i32::try_from(id).ok());
    loop {
        tokio::select! {
            ended = daemon.wait() => {
                let code = ended?.code().and_then(|c| u8::try_from(c).ok());
                return Ok(Some(code.map_or(ExitCode::FAILURE, ExitCode::from)));
            }
            _ = term.recv() => {}
            _ = int.recv() => {}
            _ = closed.recv() => {}
        }
        if let Some(pid) = pid {
            let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
        }
    }
}
