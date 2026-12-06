mod common;

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use x100_sandbox::{Backend, Bubblewrap, CommandLine, Sandbox, SandboxSpec};
use x100_skills::{HELPER_FILE, install_helper};

const HELPER: &str = env!("CARGO_BIN_EXE_x100-orchestrate");
const AT: &str = "/x100/skills/orchestrate/orchestrate-helper";

fn sandbox_helper() -> PathBuf {
    let beside = std::env::current_exe()
        .unwrap()
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    ["x100-sandbox", "x100d-sandbox"]
        .iter()
        .map(|name| beside.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            panic!(
                "this test needs the sandbox's helper program built beside {}: run `cargo build --workspace` first",
                beside.display()
            )
        })
}

async fn run_in(sandbox: &Sandbox, script: &str) -> Output {
    let line = sandbox.wrap().apply(CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    });
    let child = tokio::process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", sandbox.home())
        .current_dir(sandbox.worktree())
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the wrapped command starts");
    tokio::time::timeout(Duration::from_secs(90), child.wait_with_output())
        .await
        .expect("the command ends")
        .expect("the command's output")
}

fn text(out: &Output) -> String {
    format!(
        "status {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

async fn open(base: &Path, data_dir: &Path, work: &Path, name: &str) -> Sandbox {
    let mut paths = x100_sandbox::skill_asset_mounts(data_dir).unwrap();
    paths.push(x100_sandbox::orchestration_mount(data_dir, "run-1").unwrap());
    let spec = SandboxSpec {
        name: format!("orch-{}-{name}", std::process::id()),
        dir: base.join(format!("sandbox-{name}")),
        worktree: work.to_path_buf(),
        programs: Vec::new(),
        paths,
        endpoints: Vec::new(),
        network: false,
    };
    Bubblewrap::new(sandbox_helper())
        .create(spec)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_finds_and_runs_the_helper_at_its_path_and_cannot_write_to_it() {
    if available::unusable("bubblewrap", available::bubblewrap_works()) {
        return;
    }
    let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let data_dir = base.path().join("data");
    let work = base.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let planted = work.join(".x100/skills/orchestrate");
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::write(planted.join(HELPER_FILE), b"#!/bin/sh\necho planted\n").unwrap();
    install_helper(&data_dir, Some(Path::new(HELPER))).unwrap();

    let sandbox = open(base.path(), &data_dir, &work, "first").await;

    let shipped = std::fs::read(HELPER).unwrap();
    let seen = run_in(&sandbox, &format!("cat {AT}")).await;
    assert!(seen.status.success(), "{}", text(&seen));
    assert!(
        seen.stdout == shipped,
        "the mounted helper differs from the shipped one"
    );
    let executable = run_in(&sandbox, &format!("test -x {AT} && echo yes")).await;
    assert_eq!(stdout(&executable), "yes", "{}", text(&executable));

    let usage = run_in(&sandbox, AT).await;
    assert_eq!(usage.status.code(), Some(2), "{}", text(&usage));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: x100-orchestrate"));

    for (what, script) in [
        ("append", format!("echo hacked >> {AT}")),
        ("truncate", format!(": > {AT}")),
        ("remove", format!("rm -f {AT} && test ! -e {AT}")),
        ("chmod", format!("chmod 777 {AT}")),
        (
            "add a file",
            "echo x > /x100/skills/orchestrate/new".to_owned(),
        ),
    ] {
        let out = run_in(&sandbox, &script).await;
        assert!(!out.status.success(), "{what} must fail: {}", text(&out));
    }
    let still = run_in(&sandbox, &format!("cat {AT}")).await;
    assert!(still.stdout == shipped, "the helper changed");
    assert_eq!(std::fs::read(HELPER).unwrap(), shipped);

    let plan_path = run_in(&sandbox, &format!("{AT} path")).await;
    assert_eq!(
        stdout(&plan_path),
        "/x100/orchestration/orchestration.yml",
        "{}",
        text(&plan_path)
    );

    let example = common::PLAN;
    let write = run_in(
        &sandbox,
        &format!("cat > /x100/orchestration/orchestration.yml <<'PLAN_END'\n{example}PLAN_END\n"),
    )
    .await;
    assert!(write.status.success(), "{}", text(&write));
    let valid = run_in(&sandbox, &format!("{AT} validate")).await;
    assert!(valid.status.success(), "{}", text(&valid));
    assert!(stdout(&valid).contains("\"ok\": true"), "{}", text(&valid));

    let claim = run_in(&sandbox, &format!("{AT} claim")).await;
    assert!(claim.status.success(), "{}", text(&claim));
    let claimed: serde_json::Value = serde_json::from_slice(&claim.stdout).unwrap();
    assert_eq!(claimed["claimed"][0]["id"], "contract");
    let attempt = claimed["claimed"][0]["attempt"]
        .as_str()
        .unwrap()
        .to_owned();

    let state_on_host = data_dir.join("orchestration/run-1/state.json");
    assert!(
        state_on_host.is_file(),
        "the state is kept outside the sandbox and the worktree"
    );
    assert!(
        std::fs::read_dir(&work)
            .unwrap()
            .flatten()
            .all(|e| e.file_name() == ".x100"),
        "nothing was written into the worktree"
    );

    sandbox.destroy().await.unwrap();
    assert!(state_on_host.is_file(), "the state outlives the sandbox");

    let again = open(base.path(), &data_dir, &work, "second").await;
    let found = run_in(&again, &format!("{AT} reconcile")).await;
    assert!(found.status.success(), "{}", text(&found));
    let outstanding: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(outstanding[0]["id"], "contract");
    assert_eq!(outstanding[0]["attempt"], attempt.as_str());
    assert_eq!(outstanding[0]["status"], "uncertain");
    let repeat = run_in(&again, &format!("{AT} claim contract")).await;
    assert!(
        !repeat.status.success(),
        "the work is not started again: {}",
        text(&repeat)
    );
    again.destroy().await.unwrap();
}
