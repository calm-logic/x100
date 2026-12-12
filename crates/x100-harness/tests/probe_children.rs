use std::path::Path;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use x100_core::harness::HarnessProvider;
use x100_harness::catalog::discover_models;

struct Started(Option<i32>);

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }
}

fn running(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .map(|(_, rest)| !rest.starts_with('Z'))
        })
        .unwrap_or(false)
}

fn fake_codex(dir: &Path, pid_file: &Path) -> std::path::PathBuf {
    let program = dir.join("codex");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nsleep 300 &\necho $! > '{}'\necho '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[]}}}}'\nexec sleep 300\n",
            pid_file.display()
        ),
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&program).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&program, permissions).unwrap();
    program
}

#[test]
fn a_probe_ends_what_the_probed_program_started_as_well_as_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("background.pid");
    let program = fake_codex(dir.path(), &pid_file);
    let mut started = Started(None);

    discover_models(
        &dir.path().join("cache.json"),
        HarnessProvider::Codex,
        &program,
        true,
    );

    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("the probed program started its own child")
        .trim()
        .parse()
        .unwrap();
    started.0 = Some(pid);
    let until = Instant::now() + Duration::from_secs(2);
    while running(pid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !running(pid),
        "the child the probed program started, {pid}, outlives the probe"
    );
}
