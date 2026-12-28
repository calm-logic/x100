#![cfg(target_os = "macos")]

use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use x100_store::Git;

const RUNS: Duration = Duration::from_secs(20);
const LASTS: &str = "4";
const LATE: Duration = Duration::from_secs(3);

fn lasting() -> Child {
    let _starting = x100_core::starting::lasting();
    Command::new("/bin/sleep")
        .arg(LASTS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn git_never_waits_for_a_program_started_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.prepare().unwrap();
    let (asked, late) = (AtomicU32::new(0), AtomicU32::new(0));
    let end = Instant::now() + RUNS;
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while Instant::now() < end {
                    let at = Instant::now();
                    git.resolve("HEAD").unwrap();
                    asked.fetch_add(1, Ordering::Relaxed);
                    if at.elapsed() > LATE {
                        late.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        for _ in 0..2 {
            s.spawn(|| {
                let mut running = Vec::new();
                while Instant::now() < end {
                    running.push(lasting());
                    std::thread::sleep(Duration::from_millis(5));
                    running.retain_mut(|c| c.try_wait().unwrap().is_none());
                }
                for mut c in running {
                    c.wait().unwrap();
                }
            });
        }
    });
    let (asked, late) = (asked.into_inner(), late.into_inner());
    assert_eq!(late, 0, "of {asked} commands");
}
