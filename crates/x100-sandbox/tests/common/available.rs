#![allow(dead_code)]

use std::sync::OnceLock;

pub fn missing(need: &str, why: &str) {
    let skip = std::env::var("X100_SKIP").unwrap_or_default();
    assert!(
        skip.split(',').map(str::trim).any(|s| s == need),
        "this test needs {need}, which this machine lacks: {why}. A run that cannot have it \
         names it in X100_SKIP (X100_SKIP={need}) to skip the tests that need it"
    );
    let thread = std::thread::current();
    let test = thread.name().unwrap_or("this test");
    eprintln!("SKIPPED {test}: needs {need}, which X100_SKIP names: {why}");
}

pub fn not_possible_on_macos(why: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let thread = std::thread::current();
    let test = thread.name().unwrap_or("this test");
    eprintln!("SKIPPED {test}: needs Linux, as it is not possible on macOS: {why}");
    true
}

pub fn unusable(backend: &str, works: bool) -> bool {
    if works {
        return false;
    }
    missing(backend, &format!("{backend} does not work on this machine"));
    true
}

fn succeeds(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn bubblewrap_works() -> bool {
    cfg!(target_os = "linux")
        && succeeds("bwrap", &["--version"])
        && succeeds("unshare", &["--user", "--map-root-user", "true"])
}

pub fn containers_work() -> bool {
    let runtime = match std::env::var("X100_CONTAINER_RUNTIME").as_deref() {
        Ok("podman") => "podman",
        _ => "docker",
    };
    cfg!(target_os = "linux") && succeeds(runtime, &["info"])
}

pub fn seatbelt_works() -> bool {
    cfg!(target_os = "macos")
        && succeeds(
            "/usr/bin/sandbox-exec",
            &["-p", "(version 1)(allow default)", "/usr/bin/true"],
        )
}

pub fn sandbox_works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| match std::env::var("X100_SANDBOX").as_deref() {
        Ok("docker") | Ok("podman") => containers_work(),
        Ok("seatbelt") => seatbelt_works(),
        Ok(_) => bubblewrap_works(),
        Err(_) if cfg!(target_os = "linux") => bubblewrap_works(),
        Err(_) => containers_work(),
    })
}

pub fn skip_without_sandbox() -> bool {
    if sandbox_works() {
        return false;
    }
    missing("sandbox", "no sandbox can be made on this machine");
    true
}

pub fn installed(program: &str) -> Option<std::path::PathBuf> {
    let found = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    });
    if found.is_none() {
        missing(
            program,
            &format!("{program} is not installed on this machine"),
        );
    }
    found
}

pub fn opted_in(var: &str, what: &str) {
    assert!(
        std::env::var(var).as_deref() == Ok("1"),
        "this test {what}, so it runs only when asked: set {var}=1 with --ignored"
    );
}
