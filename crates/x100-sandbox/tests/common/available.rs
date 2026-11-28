//! What this machine can do for a test, decided once per test process, and what a test does
//! when the machine lacks it. It is included by path into the test fixtures of every package
//! whose tests need a sandbox, a browser, a session bus or an installed program, so that one rule
//! decides for all of them and no crate exists only to hold it.
//!
//! A test that cannot run here never passes: it fails, naming what is missing. A run that knows
//! its machine lacks something says so in `X100_SKIP`, a comma-separated list of the names
//! [`missing`] is given, such as `X100_SKIP=sandbox,browser,claude`; a test that needs only what
//! the list names then returns at once and prints `SKIPPED <test>: needs <need>`, so the run asked
//! for every skip it gets and its log counts them. A test that finds what it needs prints
//! `USES <test>: <need>` instead, so a run with `--show-output` says which tests used what: the
//! project's check reads both kinds of line to tell the builder which tests ran only because they
//! granted what agents' sandboxes lack. Tests that spend money are `#[ignore]`d and opt in by a
//! variable of their own instead.

#![allow(dead_code)]

use std::sync::OnceLock;

/// A test that cannot run here because the machine lacks `need`: fails, saying `why`, unless
/// `X100_SKIP` names `need`, when it prints `SKIPPED` and the test returns.
pub fn missing(need: &str, why: &str) {
    let skip = std::env::var("X100_SKIP").unwrap_or_default();
    assert!(
        skip.split(',').map(str::trim).any(|s| s == need),
        "this test needs {need}, which this machine lacks: {why}. A run that cannot have it \
         names it in X100_SKIP (X100_SKIP={need}) to skip the tests that need it"
    );
    eprintln!(
        "SKIPPED {}: needs {need}, which X100_SKIP names: {why}",
        test()
    );
}

/// A test that found `need` on this machine says so, the counterpart of `SKIPPED`.
pub fn uses(need: &str) {
    eprintln!("USES {}: {need}", test());
}

/// The test's name as libtest prints it in `test <name> ... ok`: the harness names each test's
/// thread after it. A test with no harness of its own runs on `main`, and is named by its binary,
/// as cargo builds it with a hash after a dash.
fn test() -> String {
    let thread = std::thread::current();
    match thread.name() {
        Some(name) if name != "main" => name.to_owned(),
        _ => std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .map(|stem| match stem.rsplit_once('-') {
                Some((name, hash)) if hash.chars().all(|c| c.is_ascii_hexdigit()) => {
                    name.to_owned()
                }
                _ => stem,
            })
            .unwrap_or_else(|| "this test".to_owned()),
    }
}

/// Whether a backend's tests should be passed over on this machine: never unless `X100_SKIP`
/// names the backend, and otherwise a failure.
pub fn unusable(backend: &str, works: bool) -> bool {
    if works {
        uses(backend);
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

/// The bubblewrap backend needs Linux, `bwrap`, and user namespaces an ordinary user may make.
pub fn bubblewrap_works() -> bool {
    cfg!(target_os = "linux")
        && succeeds("bwrap", &["--version"])
        && succeeds("unshare", &["--user", "--map-root-user", "true"])
}

/// The container tests run host programs inside the container, so they need Linux as well as
/// a runtime that answers.
pub fn containers_work() -> bool {
    let runtime = match std::env::var("X100_CONTAINER_RUNTIME").as_deref() {
        Ok("podman") => "podman",
        _ => "docker",
    };
    cfg!(target_os = "linux") && succeeds(runtime, &["info"])
}

/// Whether the backend a daemon started by a test would choose can make sandboxes here: the one
/// `X100_SANDBOX` names, else bubblewrap on Linux and Docker elsewhere, as the daemon chooses.
pub fn sandbox_works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| match std::env::var("X100_SANDBOX").as_deref() {
        Ok("docker") | Ok("podman") => containers_work(),
        Ok(_) => bubblewrap_works(),
        Err(_) if cfg!(target_os = "linux") => bubblewrap_works(),
        Err(_) => containers_work(),
    })
}

/// For a test whose assertions mean something only inside a sandbox: true when it should return
/// at once because `X100_SKIP` names `sandbox`; without a sandbox it otherwise fails.
pub fn skip_without_sandbox() -> bool {
    if sandbox_works() {
        uses("sandbox");
        return false;
    }
    missing("sandbox", "no sandbox can be made on this machine");
    true
}

/// A program on `PATH`, or `None` when it is not installed and `X100_SKIP` names it; without it
/// the test otherwise fails.
pub fn installed(program: &str) -> Option<std::path::PathBuf> {
    let found = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    });
    match &found {
        Some(_) => uses(program),
        None => missing(
            program,
            &format!("{program} is not installed on this machine"),
        ),
    }
    found
}

/// For a test `#[ignore]`d because it spends money or uses the builder's own logins: run with
/// `--ignored` but without its opt-in, it fails rather than passing having done nothing.
pub fn opted_in(var: &str, what: &str) {
    assert!(
        std::env::var(var).as_deref() == Ok("1"),
        "this test {what}, so it runs only when asked: set {var}=1 with --ignored"
    );
}
