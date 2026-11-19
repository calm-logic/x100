//! Writes a stand-in program for a test to run. It is included by path into the tests of every
//! package that writes one, as `available.rs` is, so the one way that is safe holds for all.
//!
//! A test that writes a program with `std::fs::write` and runs it can fail with "Text file busy"
//! (ETXTBSY). While this process holds the file open for writing, any other thread that starts a
//! program forks a child that holds a copy of that handle until it execs, and the kernel refuses to
//! run a file that some process has open for writing. Tests run beside each other on threads that
//! start programs, so here the file is never opened by this process at all: `sh` writes it and
//! exits before the program can be run.

#![allow(dead_code)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `content` to `path` and makes it executable.
pub fn write_program(path: &Path, content: &str) {
    let mut sh = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("sh starts");
    sh.stdin
        .take()
        .expect("sh's input")
        .write_all(content.as_bytes())
        .expect("the program is written");
    let status = sh.wait().expect("sh ends");
    assert!(
        status.success(),
        "writing {} failed: {status}",
        path.display()
    );
}
