#![allow(dead_code)]

#[path = "../../../x100-sandbox/tests/common/available.rs"]
pub mod available;
pub mod fake;
pub mod terminal;

use std::path::Path;
use std::time::Duration;

use x100_core::effort::Effort;
use x100_core::harness::ModelName;
use x100_core::run::Lease;
use x100_harness::{
    CommandWrapper, ConnectionHandle, ConnectionOutput, ConnectionSpec, Expose, Permissions,
    SpawnHook, StallPolicy, ToolEndpoint,
};

pub const PATIENCE: Duration = Duration::from_secs(120);

pub fn stall_policy() -> StallPolicy {
    StallPolicy {
        silent: Duration::from_secs(5 * 60),
        while_tool_runs: Duration::from_secs(30 * 60),
        check_every: Duration::from_secs(3600),
    }
}

pub fn spec(n: u128, dir: &Path, model: &str, effort: Effort) -> ConnectionSpec {
    ConnectionSpec {
        lease: Lease::first(x100_core::id::RunId::from_u128(n)),
        model: ModelName(model.to_owned()),
        effort,
        dir: dir.to_owned(),
        state: dir.with_file_name(format!("connection-{n}")),
        wrap: CommandWrapper::identity(),
        expose: Expose::nothing(),
        tmp: None,
        system_prompt: "You are a test agent.".into(),
        initial_context: String::new(),
        tools: None,
        env: Vec::new(),
        stall: stall_policy(),
        permissions: Permissions::AllowAll,
        on_spawn: SpawnHook::ignore(),
        login: None,
        resume: None,
        session_dir: None,
        long_cache: false,
        long_history: false,
        code_mode: false,
    }
}

pub fn endpoint(url: &str) -> ToolEndpoint {
    ToolEndpoint {
        url: url.to_owned(),
        token: "drv-token-123".into(),
    }
}

pub fn unplaced(o: &ConnectionOutput) -> &ConnectionOutput {
    match o {
        ConnectionOutput::Placed {
            parent: None,
            output,
            ..
        } => output,
        other => other,
    }
}

pub fn plain(outputs: &[ConnectionOutput]) -> Vec<ConnectionOutput> {
    outputs
        .iter()
        .map(|o| match o {
            ConnectionOutput::Placed {
                parent: None,
                output,
                ..
            } => (**output).clone(),
            other => other.clone(),
        })
        .collect()
}

pub async fn next(handle: &mut ConnectionHandle) -> Option<ConnectionOutput> {
    tokio::time::timeout(PATIENCE, handle.next())
        .await
        .expect("the connection said nothing for too long")
}

pub async fn until_end(handle: &mut ConnectionHandle) -> Vec<ConnectionOutput> {
    let mut seen = Vec::new();
    while let Some(out) = next(handle).await {
        let end = matches!(
            out,
            ConnectionOutput::TurnEnded(_)
                | ConnectionOutput::Compacted
                | ConnectionOutput::Failed(_)
        );
        seen.push(out);
        if end {
            return seen;
        }
    }
    seen
}

pub async fn until(
    handle: &mut ConnectionHandle,
    wanted: impl Fn(&ConnectionOutput) -> bool,
) -> (Vec<ConnectionOutput>, ConnectionOutput) {
    let mut seen = Vec::new();
    loop {
        let out = next(handle)
            .await
            .unwrap_or_else(|| panic!("the stream ended before the output wanted; saw {seen:#?}"));
        if wanted(&out) {
            return (seen, out);
        }
        seen.push(out);
    }
}

pub async fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub fn process_alive(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

pub fn read_pid(path: &Path) -> Option<i32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[allow(unused_imports)]
pub use available::installed;
