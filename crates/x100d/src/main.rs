//! `x100d [--data-dir DIR] [--scripts-dir DIR] [--fake-harness PROGRAM] [--fake-clock MILLIS]
//! [--seed N]`, or `x100d relay [the same]` to reach that daemon over standard input and output.
//!
//! A daemon that stops to move onto the program installed over its own starts that program in its
//! place, with the same arguments, once nothing of its own runs.

use std::ffi::OsString;
use std::process::ExitCode;
use std::time::Duration;

use x100d::{Config, Daemon, Ended};

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "build-id") {
        println!("{}", x100_proto::BUILD);
        return ExitCode::SUCCESS;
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");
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
    // Every task goes with the runtime, and the daemon's log and its lock with them, before the
    // new build is started to take them.
    runtime.shutdown_timeout(Duration::from_secs(10));
    match ended {
        None => ExitCode::FAILURE,
        Some(Ended::Stopped) => ExitCode::SUCCESS,
        Some(Ended::Upgrade(program)) => {
            // In the same process group as this one, so it is stopped as this one would be.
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let relayed = runtime.block_on(x100d::relay(args));
    // Reading standard input blocks a thread, which must not hold the exit up.
    runtime.shutdown_background();
    match relayed {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100d relay: {e}");
            ExitCode::FAILURE
        }
    }
}
