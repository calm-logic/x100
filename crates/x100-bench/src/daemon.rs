//! The daemon a run of an x100 arm drives: one of its own on the run's data directory, started
//! and stopped by the runner, or one the operator started and connected, which it attaches to.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use x100_client::{Client, Options};

/// Where the daemon's programs are: beside the runner's own, as a build puts them.
#[derive(Debug, Clone)]
pub struct Programs {
    pub x100d: PathBuf,
    pub fake_harness: PathBuf,
    /// The sandbox's helper, for the solo arm's sandboxes.
    pub sandbox_helper: PathBuf,
    /// This runner, which is also the eval's command, `x100-bench score`.
    pub bench: PathBuf,
}

impl Programs {
    /// The programs in `dir`, as `cargo build` leaves them.
    pub fn in_dir(dir: &Path, bench: PathBuf) -> Programs {
        Programs {
            x100d: dir.join("x100d"),
            fake_harness: dir.join("x100d-fake-harness"),
            sandbox_helper: dir.join("x100d-sandbox"),
            bench,
        }
    }

    /// The programs beside the running one.
    pub fn beside_me() -> Result<Programs, String> {
        let me = std::env::current_exe().map_err(|e| format!("where am I: {e}"))?;
        let dir = me.parent().ok_or("the runner has no directory")?;
        let programs = Programs::in_dir(dir, me.clone());
        for p in [
            &programs.x100d,
            &programs.fake_harness,
            &programs.sandbox_helper,
        ] {
            if !p.exists() {
                return Err(format!(
                    "{} is missing: build the workspace (`cargo build --workspace`) so the \
                     daemon's programs are beside x100-bench",
                    p.display()
                ));
            }
        }
        Ok(programs)
    }
}

/// The fake harness and the fake clock, for a run whose numbers come from scripts.
#[derive(Debug, Clone)]
pub struct Fake {
    pub scripts: PathBuf,
    /// Where the fake clock starts, in milliseconds since 1970.
    pub clock: u64,
    pub seed: u64,
}

/// A daemon the runner started, stopped when dropped.
pub struct Daemon {
    child: Option<Child>,
    pub socket: PathBuf,
}

/// The longest Unix socket path, less a margin.
const SOCKET_MAX: usize = 100;

impl Daemon {
    pub fn start(
        programs: &Programs,
        data: &Path,
        projects: &Path,
        fake: Option<&Fake>,
    ) -> Result<Daemon, String> {
        let socket = data.join("x100d.sock");
        if socket.as_os_str().len() > SOCKET_MAX {
            return Err(format!(
                "{} is too long a path for a socket: give the run a shorter output directory",
                socket.display()
            ));
        }
        std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
        let mut c = Command::new(&programs.x100d);
        c.arg("--data-dir")
            .arg(data)
            .arg("--projects-root")
            .arg(projects);
        if let Some(fake) = fake {
            c.arg("--scripts-dir")
                .arg(&fake.scripts)
                .arg("--fake-harness")
                .arg(&programs.fake_harness)
                .arg("--fake-clock")
                .arg(fake.clock.to_string())
                .arg("--seed")
                .arg(fake.seed.to_string());
        }
        let log = std::fs::File::create(data.join("x100d.log"))
            .map_err(|e| format!("the daemon's log: {e}"))?;
        let child = c
            // The vault's key is a file in the run's data directory, never in the builder's
            // keychain, and the daemon finds none of the builder's Homebox or GitHub.
            .env("X100_NO_KEYCHAIN", "1")
            .env("X100_DOCKER", "/nonexistent/x100-bench/docker")
            .env("X100_GH", "/nonexistent/x100-bench/gh")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(|e| format!("{} could not start: {e}", programs.x100d.display()))?;
        Ok(Daemon {
            child: Some(child),
            socket,
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// SIGTERM, so the daemon stops its drivers and sandboxes, and a wait for it to go.
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(child.id() as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < until {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop();
    }
}

pub async fn connect(socket: &Path) -> Result<Client, String> {
    let mut options = Options::new(socket, "x100-bench");
    options.startup_timeout = Duration::from_secs(60);
    Client::connect(options)
        .await
        .map_err(|e| format!("the daemon at {} does not answer: {e}", socket.display()))
}
