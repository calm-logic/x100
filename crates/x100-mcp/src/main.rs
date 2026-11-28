//! `x100-mcp [--socket PATH] [--daemon PATH] [--connect-timeout SECS]`: the builder's MCP server on
//! stdin and stdout. It finds the daemon the way the app and `x100` do, starting `x100d` beside it
//! if nothing answers.

use std::process::ExitCode;
use std::time::Duration;

use rmcp::ServiceExt;
use x100_client::Options;
use x100_mcp::Server;

const USAGE: &str = "\
usage: x100-mcp [--socket PATH] [--daemon PATH] [--connect-timeout SECS]

The builder's MCP server, on stdin and stdout. Register it with Claude Code:
  claude mcp add x100 -- /path/to/x100-mcp
";

fn main() -> ExitCode {
    let mut socket = None;
    let mut daemon = None;
    let mut timeout = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{a} needs {what}"));
        let parsed = match a.as_str() {
            "--socket" => value("a path").map(|v| socket = Some(v.into())),
            "--daemon" => value("a path").map(|v| daemon = Some(v.into())),
            "--connect-timeout" => value("seconds").and_then(|v| {
                let secs: u64 = v.parse().map_err(|_| format!("{v} is not a number"))?;
                timeout = Some(Duration::from_secs(secs));
                Ok(())
            }),
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => Err(format!("unknown argument {other}")),
        };
        if let Err(e) = parsed {
            eprintln!("x100-mcp: {e}");
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    let mut options = match Options::from_flags("x100-mcp", socket, daemon) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("x100-mcp: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(t) = timeout {
        options.startup_timeout = t;
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("x100-mcp: could not start: {e}");
            return ExitCode::FAILURE;
        }
    };
    let served = runtime.block_on(async {
        let running = Server::new(options).serve(rmcp::transport::stdio()).await?;
        running.waiting().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    });
    runtime.shutdown_background();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("x100-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
