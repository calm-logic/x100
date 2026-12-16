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
    let (motion, setting) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = motion.send(x100_app::platform::reduces_motion());
    });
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
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("x100-app: could not start: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (client, ready) = {
        let _inside = runtime.enter();
        Client::start(options)
    };
    x100_app::platform::startup("the client started connecting");
    let failed = std::rc::Rc::new(std::cell::Cell::new(false));
    let failure = failed.clone();
    let ran = x100_app::platform::run(move |cx: &mut App| {
        x100_app::platform::startup("the platform started");
        cx.set_reduce_motion(true);
        cx.spawn(async move |cx| {
            if let Ok(reduce_motion) = setting.await {
                let _ = cx.update(|cx| cx.set_reduce_motion(reduce_motion));
            }
        })
        .detach();
        x100_app::init(cx);
        x100_app::zoom::remember(cx, x100_app::zoom::Zoom::here());
        if let Some(tabs) = x100_app::tabs::saved::TabsFolder::here() {
            cx.set_global(tabs);
        }

        if let Some(dir) = dirs::config_local_dir() {
            x100_app::acknowledgement::remember(cx, dir.join("x100").join("acknowledged-needs"));
        }
        x100_app::platform::startup("fonts and keys set up");
        if let Err(e) = x100_app::open_main(
            cx,
            client,
            ready,
            x100_app::session::desktop(),
            failure.clone(),
        ) {
            eprintln!("x100-app: could not open a window: {e:#}");
            failure.set(true);
            cx.quit();
            return;
        }
        x100_app::platform::startup("the main window opened");
        x100_app::platform::started();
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
