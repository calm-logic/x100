//! The preview helper: one OS web view in a process of its own, embedded inside the app's window.
//!
//! `x100-preview --parent <window id>`. It reads [`x100_preview::Command`]s on standard input,
//! writes [`x100_preview::Event`]s on standard output, and quits when its input closes.

#[cfg(all(unix, feature = "webkit"))]
mod linux;
#[cfg(all(windows, feature = "webview2"))]
#[allow(unsafe_code)]
mod windows;

use std::process::ExitCode;

fn main() -> ExitCode {
    let parent = match parse_args() {
        Ok(parent) => parent,
        Err(e) => {
            eprintln!("x100-preview: {e}");
            return ExitCode::from(2);
        }
    };
    let result = run(parent);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100-preview: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_args() -> Result<u64, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, id] if flag == "--parent" => {
            id.parse().map_err(|_| format!("not a window id: {id}"))
        }
        _ => Err("usage: x100-preview --parent <window id>".into()),
    }
}

#[cfg(all(unix, feature = "webkit"))]
fn run(parent: u64) -> Result<(), String> {
    linux::run(parent)
}

#[cfg(all(windows, feature = "webview2"))]
fn run(parent: u64) -> Result<(), String> {
    windows::run(parent)
}

#[cfg(not(any(all(unix, feature = "webkit"), all(windows, feature = "webview2"))))]
fn run(_parent: u64) -> Result<(), String> {
    Err("built without a platform web view backend (enable `webkit` on Linux or `webview2` on Windows)".into())
}
