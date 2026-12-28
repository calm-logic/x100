use std::ffi::OsStr;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::error::{Error, Result, io};

const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "x100"),
    ("GIT_AUTHOR_EMAIL", "x100@localhost"),
    ("GIT_COMMITTER_NAME", "x100"),
    ("GIT_COMMITTER_EMAIL", "x100@localhost"),
];

fn command(dir: &Path, args: &[&OsStr], env: &[(&str, &OsStr)]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_MERGE_AUTOEDIT", "no");
    for (k, v) in IDENTITY {
        c.env(k, v);
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

fn started(command: &mut Command) -> std::io::Result<std::process::Child> {
    let _starting = x100_core::starting::brief();
    command.spawn()
}

pub(crate) fn raw(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    stdin: Option<&[u8]>,
) -> Result<Output> {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let mut c = command(dir, &args, env);
    let Some(input) = stdin else {
        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        return started(&mut c)
            .and_then(std::process::Child::wait_with_output)
            .map_err(io(dir));
    };
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = started(&mut c).map_err(io(dir))?;
    let mut pipe = child.stdin.take().expect("stdin was piped");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&input);
    });
    let output = child.wait_with_output().map_err(io(dir));
    let _ = writer.join();
    output
}

pub(crate) fn run(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    stdin: Option<&[u8]>,
) -> Result<Output> {
    let o = raw(dir, args, env, stdin)?;
    if o.status.success() {
        Ok(o)
    } else {
        Err(Error::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&o.stderr).trim().to_owned(),
        })
    }
}

pub(crate) fn out(dir: &Path, args: &[&str]) -> Result<String> {
    let o = run(dir, args, &[], None)?;
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}
