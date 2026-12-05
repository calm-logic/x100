//! The app sends no desktop notification with `X100_DESKTOP_NOTIFICATIONS=off`, the one guard
//! between a capture and the builder's own desktop. Shown on a session bus the test starts, with a
//! monitor on it: the app's notifier called with the variable off puts nothing on that bus, and
//! called with the variable unset, on the same bus, it puts one notification there. Every process
//! that could reach a bus is given that bus's address and nothing else of the test's environment,
//! so nothing reaches a bus the test did not start.
//!
//! The notifier reads the variable and the bus's address from its environment, which a test may
//! not change in its own process, so a process of its own calls it: this file's program, run
//! again with [`CALLER`] set. That is why it has its own `main`.
//!
//! On a machine with no `dbus-daemon` or `dbus-monitor` the test fails, unless the run names
//! `session-bus` in `X100_SKIP` (see `x100-sandbox/tests/common/available.rs`). Off Linux it is
//! passed over and says so: there the notifier reaches the system's notification centre, which no
//! bus of the test's own stands in for, so there is nothing for it to show.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

/// Set in the process that calls the notifier.
const CALLER: &str = "X100_TEST_NOTIFIER_CALLER";
/// What the caller sends, so the monitor counts only this test's notification.
const TITLE: &str = "x100 desktop_off test";

fn main() {
    if std::env::var_os(CALLER).is_some() {
        let notify = x100_app::session::desktop();
        notify(TITLE.into(), "Sent by a test to a bus of its own.".into());
        // The notifier sends from a thread of its own; this process must outlive it.
        std::thread::sleep(Duration::from_secs(3));
        return;
    }
    // Nextest discovers custom harness tests with the libtest list arguments.
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--ignored") {
        return;
    }
    if args.iter().any(|arg| arg == "--list") {
        println!("desktop_off: test");
        return;
    }
    if !cfg!(target_os = "linux") {
        println!("SKIPPED desktop_off: needs Linux, whose session bus it tests");
        return;
    }
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a temporary directory");
    let bus = match Bus::start(dir.path()) {
        Ok(bus) => bus,
        Err(why) => {
            available::missing(
                "session-bus",
                &format!("desktop_off: no session bus of the test's own: {why}"),
            );
            return;
        }
    };
    let monitor = match Monitor::start(&bus.address) {
        Ok(monitor) => monitor,
        Err(why) => {
            available::missing("session-bus", &format!("desktop_off: {why}"));
            return;
        }
    };

    call_notifier(&bus.address, Some("off"));
    // The caller has exited, so whatever it sent has reached the bus; the monitor is given time
    // to print it.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        monitor.notifications(),
        0,
        "with {} off nothing reaches the bus: {:#?}",
        x100_app::session::NOTIFICATIONS_ENV,
        monitor.lines()
    );

    call_notifier(&bus.address, None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while monitor.notifications() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        monitor.notifications(),
        1,
        "with the variable unset the notifier reaches the test's bus, so the monitor would have \
         seen one: {:#?}",
        monitor.lines()
    );
    println!("test desktop_off ... ok");
}

/// Runs this program again to call the app's notifier, on `address` alone, with the variable
/// set to `value` or unset, and waits for it to end.
fn call_notifier(address: &str, value: Option<&str>) {
    let mut caller = Command::new(std::env::current_exe().expect("this program"));
    caller
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env(CALLER, "1");
    if let Some(value) = value {
        caller.env(x100_app::session::NOTIFICATIONS_ENV, value);
    }
    let status = caller.status().expect("the caller runs");
    assert!(status.success(), "the caller failed: {status}");
}

/// A session bus of the test's own, ended with the test. It starts no service: the system's
/// session configuration would start the desktop's notification service on the first `Notify`.
struct Bus {
    child: Child,
    address: String,
}

/// A bus with no service directories, so nothing is started on it, and no policy in the way of
/// the monitor.
const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=BUS</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

impl Bus {
    fn start(dir: &Path) -> Result<Bus, String> {
        let config = dir.join("bus.conf");
        let socket = dir.join("bus").display().to_string();
        std::fs::write(&config, CONFIG.replace("BUS", &socket))
            .map_err(|e| format!("the bus's configuration cannot be written: {e}"))?;
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("dbus-daemon does not start: {e}"))?;
        let mut address = String::new();
        let read = BufReader::new(child.stdout.take().expect("piped")).read_line(&mut address);
        let address = address.trim().to_owned();
        if read.is_err() || !address.starts_with("unix:path=") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "dbus-daemon printed no address of ours: {address:?}"
            ));
        }
        Ok(Bus { child, address })
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `dbus-monitor` on the test's bus, its lines kept as they come.
struct Monitor {
    child: Child,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Monitor {
    fn start(address: &str) -> Result<Monitor, String> {
        let mut child = Command::new("dbus-monitor")
            .args(["--address", address])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("dbus-monitor does not start: {e}"))?;
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let kept = Arc::clone(&lines);
        let out = child.stdout.take().expect("piped");
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                kept.lock().unwrap().push(line);
            }
        });
        let monitor = Monitor { child, lines };
        // It prints the bus's greeting once it is listening.
        let deadline = Instant::now() + Duration::from_secs(10);
        while monitor.lines().is_empty() {
            if Instant::now() > deadline {
                return Err("dbus-monitor never listened".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(monitor)
    }

    fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    /// Notifications this test sent: each is a call of `Notify` whose title is [`TITLE`].
    fn notifications(&self) -> usize {
        let lines = self.lines();
        lines
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                l.contains("member=Notify")
                    && lines[*i..]
                        .iter()
                        .take(12)
                        .any(|l| l.contains(&format!("\"{TITLE}\"")))
            })
            .count()
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
