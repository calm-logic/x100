use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

const CALLER: &str = "X100_TEST_NOTIFIER_CALLER";
const TITLE: &str = "x100 desktop_off test";

fn main() {
    if std::env::var_os(CALLER).is_some() {
        let notify = x100_app::session::desktop();
        notify(TITLE.into(), "Sent by a test to a bus of its own.".into());
        std::thread::sleep(Duration::from_secs(3));
        return;
    }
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

struct Bus {
    child: Child,
    address: String,
}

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
