#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use x100_proto::BUILD;

pub fn check_x100d_build_id(path: &Path) -> Result<(), String> {
    let out = Command::new(path)
        .arg("build-id")
        .output()
        .unwrap_or_else(|e| panic!("x100d build-id failed to run at {}: {e}", path.display()));
    let daemon_build = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if daemon_build == BUILD {
        Ok(())
    } else {
        Err(daemon_build)
    }
}

pub fn binary_in_dir(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    if !path.exists() {
        panic!(
            "x100d binary not found at {}: run `cargo build -p x100d`",
            path.display()
        );
    }
    if name == "x100d"
        && let Err(daemon_build) = check_x100d_build_id(&path)
    {
        panic!(
            "x100d in {} is build {daemon_build}, this test is build {BUILD}: \
             run `cargo build -p x100d`",
            path.display()
        );
    }
    path
}

pub fn binary(name: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test's path");
    let dir = exe
        .parent()
        .and_then(Path::parent)
        .expect("target/<profile>/deps");
    binary_in_dir(dir, name)
}
