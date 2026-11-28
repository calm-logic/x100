//! `x100-app`: the desktop app. It connects to the daemon's socket, starting `x100d` if nothing
//! answers, and opens the window.
//!
//! Usage: `x100-app [--socket PATH] [--daemon PATH]`. Without `--socket` the daemon's default
//! socket is used, and an `x100d` beside this program is started if nothing answers there. With
//! `--socket`, a daemon is started only if `--daemon` names one, with the socket's directory as
//! its data directory. On Windows both are paths inside WSL, where `x100d relay` reaches the daemon
//! and starts it.

// Hide the console window on Windows release builds so launching from the Start Menu or taskbar
// opens only the app window; debug builds keep the console for diagnostics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use gpui::App;
use x100_client::{Client, Options};

struct Args {
    socket: Option<PathBuf>,
    daemon: Option<PathBuf>,
}

fn args() -> Result<Args, String> {
    let mut args = Args {
        socket: None,
        daemon: None,
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{} needs a path", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--socket") => args.socket = Some(value()?),
            Some("--daemon") => args.daemon = Some(value()?),
            Some("-h" | "--help") => {
                return Err("usage: x100-app [--socket PATH] [--daemon PATH]".into());
            }
            _ => return Err(format!("unknown argument {}", arg.to_string_lossy())),
        }
    }
    Ok(args)
}

fn options(args: Args) -> Result<Options, String> {
    Options::from_flags("x100-app", args.socket, args.daemon)
}

fn main() -> ExitCode {
    x100_app::platform::began();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    x100_app::platform::startup("main began");
    // Reading the desktop's setting may start a process; it runs while GPUI starts.
    let motion = std::thread::spawn(x100_app::platform::reduces_motion);
    let options = match args()
        .and_then(options)
        .and_then(|o| x100_app::platform::display_named().map(|()| o))
    {
        Ok(options) => options,
        Err(e) => {
            eprintln!("x100-app: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The client's connection runs on Tokio. GPUI's tasks only await its channels, which need no
    // runtime of their own.
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("x100-app: could not start: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The client starts connecting now, which can take seconds when the daemon has to be started,
    // and the window does not wait for it.
    let (client, ready) = {
        let _inside = runtime.enter();
        Client::start(options)
    };
    x100_app::platform::startup("the client started connecting");
    let failed = std::rc::Rc::new(std::cell::Cell::new(false));
    let failure = failed.clone();
    let ran = x100_app::platform::run(move |cx: &mut App| {
        x100_app::platform::startup("the platform started");
        let reduce_motion = motion.join().unwrap_or(false);
        x100_app::platform::startup("the desktop's motion setting read");
        cx.set_reduce_motion(reduce_motion);
        x100_app::init(cx);
        x100_app::platform::startup("fonts and keys set up");
        if let Err(e) = x100_app::start(cx, client, ready, failure.clone(), reduce_motion) {
            eprintln!("x100-app: could not open a window: {e:#}");
            failure.set(true);
            cx.quit();
            return;
        }
        x100_app::platform::started();
        // The opening's window closes on its own once the main window is up.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
    runtime.shutdown_background();
    if let Err(e) = ran {
        eprintln!("x100-app: {e}");
        return ExitCode::FAILURE;
    }
    if failed.get() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
