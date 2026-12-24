use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

fn args() -> Vec<String> {
    let given: Vec<String> = std::env::args().skip(1).collect();
    match std::env::var(x100_orchestrate::DIR_ENV) {
        Ok(dir) if !dir.is_empty() && given.first().is_none_or(|a| a != "--dir") => {
            ["--dir".to_owned(), dir].into_iter().chain(given).collect()
        }
        _ => given,
    }
}

fn main() -> ExitCode {
    let args = args();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match x100_orchestrate::run(&args, now) {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::from(failure.code())
        }
    }
}
