#[cfg(all(unix, feature = "webkit"))]
mod linux;
#[cfg(all(windows, feature = "webview2"))]
#[allow(unsafe_code)]
mod windows;

use std::process::ExitCode;

use x100_preview::Pages;

fn main() -> ExitCode {
    let (parent, pages) = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            eprintln!("x100-preview: {e}");
            return ExitCode::from(2);
        }
    };
    let result = run(parent, pages);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100-preview: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_args() -> Result<(u64, Pages), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [parent, id, pages, name] if parent == "--parent" && pages == "--pages" => {
            let id = id.parse().map_err(|_| format!("not a window id: {id}"))?;
            let pages = Pages::ALL.into_iter().find(|p| p.name() == name);
            Ok((
                id,
                pages.ok_or_else(|| format!("not a kind of page: {name}"))?,
            ))
        }
        _ => Err("usage: x100-preview --parent <window id> --pages <web|document>".into()),
    }
}

#[cfg(all(unix, feature = "webkit"))]
fn run(parent: u64, pages: Pages) -> Result<(), String> {
    linux::run(parent, pages)
}

#[cfg(all(windows, feature = "webview2"))]
fn run(parent: u64, pages: Pages) -> Result<(), String> {
    windows::run(parent, pages)
}

#[cfg(not(any(all(unix, feature = "webkit"), all(windows, feature = "webview2"))))]
fn run(_parent: u64, _pages: Pages) -> Result<(), String> {
    Err("built without a platform web view backend (enable `webkit` on Linux or `webview2` on Windows)".into())
}
