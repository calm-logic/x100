use std::ffi::OsString;
use std::process::ExitCode;
use std::time::Duration;

use x100d::{Config, Daemon, Ended};

const DAEMON_WORKERS: usize = 4;
const RELAY_WORKERS: usize = 1;

fn runtime(workers: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("a runtime")
}

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "build-id") {
        println!("{}", x100_proto::BUILD);
        return ExitCode::SUCCESS;
    }
    if let Err(e) = x100d::keep_open_files_from_children() {
        eprintln!("x100d: could not keep the files it was started with from its agents: {e}");
        return ExitCode::FAILURE;
    }
    if args.first().is_some_and(|a| a == "relay") {
        args.remove(0);
        return relay(args);
    }
    let config = match Config::from_args(args.iter().cloned(), |k| std::env::var_os(k)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("x100d: {e}");
            return ExitCode::from(2);
        }
    };
    match runtime(RELAY_WORKERS).block_on(x100d::left_behind(&args)) {
        Ok(None) => {}
        Ok(Some(code)) => return code,
        Err(e) => {
            eprintln!("x100d: could not leave the terminal it was started from: {e}");
            return ExitCode::FAILURE;
        }
    }
    let runtime = runtime(DAEMON_WORKERS);
    let ended = runtime.block_on(async {
        let daemon = match Daemon::start(config).await {
            Ok(d) => d,
            Err(e) => {
                eprintln!("x100d: {e}");
                return None;
            }
        };
        let stop = daemon.stop_handle();
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            let (mut term, mut int) = (
                signal(SignalKind::terminate()).expect("a SIGTERM handler"),
                signal(SignalKind::interrupt()).expect("a SIGINT handler"),
            );
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            stop.now();
        });
        Some(daemon.run().await)
    });
    runtime.shutdown_timeout(Duration::from_secs(10));
    match ended {
        None => ExitCode::FAILURE,
        Some(Ended::Stopped) => ExitCode::SUCCESS,
        Some(Ended::Upgrade(program)) => {
            match x100d::restart_command(program.clone(), &args).spawn() {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("x100d: could not start {}: {e}", program.display());
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn relay(args: Vec<OsString>) -> ExitCode {
    let runtime = runtime(RELAY_WORKERS);
    let relayed = runtime.block_on(x100d::relay(args));
    runtime.shutdown_background();
    match relayed {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100d relay: {e}");
            ExitCode::FAILURE
        }
    }
}
