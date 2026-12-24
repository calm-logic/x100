mod common;

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use x100_sandbox::{Backend, CommandLine, Sandbox, SandboxSpec};
use x100_skills::{HELPER_FILE, install_helper};

const HELPER: &str = env!("CARGO_BIN_EXE_x100-orchestrate");

struct Opened {
    sandbox: Sandbox,
    helper: String,
    dir: PathBuf,
}

#[cfg(target_os = "macos")]
fn unusable() -> bool {
    available::unusable("seatbelt", available::seatbelt_works())
}

#[cfg(not(target_os = "macos"))]
fn unusable() -> bool {
    available::unusable("bubblewrap", available::bubblewrap_works())
}

#[cfg(target_os = "macos")]
fn backend() -> impl Backend {
    x100_sandbox::Seatbelt::new(sandbox_helper())
}

#[cfg(not(target_os = "macos"))]
fn backend() -> impl Backend {
    x100_sandbox::Bubblewrap::new(sandbox_helper())
}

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

async fn run_in(opened: &Opened, script: &str) -> Output {
    let sandbox = &opened.sandbox;
    let line = sandbox.wrap().apply(CommandLine {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    });
    let child = tokio::process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", sandbox.home())
        .envs(x100_sandbox::orchestration_env(&opened.dir))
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

async fn open(
    base: &Path,
    data_dir: &Path,
    project_dir: &Path,
    work: &Path,
    name: &str,
    run: &str,
) -> Opened {
    let backend = backend();
    let mut paths = x100_sandbox::skill_asset_mounts(data_dir, backend.placing()).unwrap();
    let installed = x100_skills::installed_helper(data_dir).unwrap();
    let helper = paths
        .iter()
        .find(|m| m.from() == Some(installed.as_path()))
        .unwrap()
        .path
        .join(HELPER_FILE);
    let orchestration =
        x100_sandbox::orchestration_mount(project_dir, run, backend.placing()).unwrap();
    let dir = orchestration.path.clone();
    paths.push(orchestration);
    let spec = SandboxSpec {
        name: format!("orch-{}-{name}", std::process::id()),
        dir: base.join(format!("sandbox-{name}")),
        worktree: work.to_path_buf(),
        programs: Vec::new(),
        paths,
        endpoints: Vec::new(),
        network: false,
    };
    Opened {
        sandbox: backend.create(spec).await.unwrap(),
        helper: helper.display().to_string(),
        dir,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_finds_and_runs_the_helper_at_its_path_and_cannot_write_to_it() {
    if unusable() {
        return;
    }
    let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let data_dir = base.path().join("data");
    let project_dir = data_dir.join("projects/prj-1");
    let work = base.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let planted = work.join(".x100/skills/orchestrate");
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::write(planted.join(HELPER_FILE), b"#!/bin/sh\necho planted\n").unwrap();
    install_helper(&data_dir, Some(Path::new(HELPER))).unwrap();

    let sandbox = open(
        base.path(),
        &data_dir,
        &project_dir,
        &work,
        "first",
        "run-1",
    )
    .await;
    let at = sandbox.helper.clone();
    let assets = Path::new(&at).parent().unwrap().display().to_string();
    let orch = sandbox.dir.display().to_string();

    let shipped = std::fs::read(HELPER).unwrap();
    let seen = run_in(&sandbox, &format!("cat {at}")).await;
    assert!(seen.status.success(), "{}", text(&seen));
    assert!(
        seen.stdout == shipped,
        "the mounted helper differs from the shipped one"
    );
    let executable = run_in(&sandbox, &format!("test -x {at} && echo yes")).await;
    assert_eq!(stdout(&executable), "yes", "{}", text(&executable));

    let usage = run_in(&sandbox, &at).await;
    assert_eq!(usage.status.code(), Some(2), "{}", text(&usage));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: x100-orchestrate"));

    for (what, script) in [
        ("append", format!("echo hacked >> {at}")),
        ("truncate", format!(": > {at}")),
        ("remove", format!("rm -f {at} && test ! -e {at}")),
        ("chmod", format!("chmod 777 {at}")),
        ("add a file", format!("echo x > {assets}/new")),
    ] {
        let out = run_in(&sandbox, &script).await;
        assert!(!out.status.success(), "{what} must fail: {}", text(&out));
    }
    let still = run_in(&sandbox, &format!("cat {at}")).await;
    assert!(still.stdout == shipped, "the helper changed");
    assert_eq!(std::fs::read(HELPER).unwrap(), shipped);

    let plan_path = run_in(&sandbox, &format!("{at} path")).await;
    assert_eq!(
        stdout(&plan_path),
        format!("{orch}/orchestration.yml"),
        "{}",
        text(&plan_path)
    );

    let example = common::PLAN;
    let write = run_in(
        &sandbox,
        &format!("cat > {orch}/orchestration.yml <<'PLAN_END'\n{example}PLAN_END\n"),
    )
    .await;
    assert!(write.status.success(), "{}", text(&write));
    let valid = run_in(&sandbox, &format!("{at} validate")).await;
    assert!(valid.status.success(), "{}", text(&valid));
    assert!(stdout(&valid).contains("\"ok\": true"), "{}", text(&valid));

    let claim = run_in(&sandbox, &format!("{at} claim")).await;
    assert!(claim.status.success(), "{}", text(&claim));
    let claimed: serde_json::Value = serde_json::from_slice(&claim.stdout).unwrap();
    assert_eq!(claimed["claimed"][0]["id"], "contract");
    let attempt = claimed["claimed"][0]["attempt"]
        .as_str()
        .unwrap()
        .to_owned();

    let state_on_host = project_dir.join("orchestration/run-1/state.json");
    assert!(
        state_on_host.is_file(),
        "the state is kept under the project directory and outside the worktree"
    );
    assert!(
        std::fs::read_dir(&work)
            .unwrap()
            .flatten()
            .all(|e| e.file_name() == ".x100"),
        "nothing was written into the worktree"
    );

    sandbox.sandbox.destroy().await.unwrap();
    assert!(state_on_host.is_file(), "the state outlives the sandbox");

    let again = open(
        base.path(),
        &data_dir,
        &project_dir,
        &work,
        "second",
        "run-1",
    )
    .await;
    let found = run_in(&again, &format!("{at} reconcile")).await;
    assert!(found.status.success(), "{}", text(&found));
    let outstanding: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(outstanding[0]["id"], "contract");
    assert_eq!(outstanding[0]["attempt"], attempt.as_str());
    assert_eq!(outstanding[0]["status"], "uncertain");
    let repeat = run_in(&again, &format!("{at} claim contract")).await;
    assert!(
        !repeat.status.success(),
        "the work is not started again: {}",
        text(&repeat)
    );
    again.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_run_cannot_read_or_write_the_first_runs_plan() {
    if unusable() {
        return;
    }
    let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let data_dir = base.path().join("data");
    let project_dir = data_dir.join("projects/prj-1");
    let work = base.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    install_helper(&data_dir, Some(Path::new(HELPER))).unwrap();

    let run1 = open(
        base.path(),
        &data_dir,
        &project_dir,
        &work,
        "iso-1",
        "run-1",
    )
    .await;
    let at = run1.helper.clone();
    let orch = run1.dir.display().to_string();
    let example = common::PLAN;
    let write1 = run_in(
        &run1,
        &format!("cat > {orch}/orchestration.yml <<'PLAN_END'\n{example}PLAN_END\n"),
    )
    .await;
    assert!(write1.status.success(), "{}", text(&write1));
    let claim1 = run_in(&run1, &format!("{at} claim")).await;
    assert!(claim1.status.success(), "{}", text(&claim1));

    let run1_dir = x100_sandbox::orchestration_dir(&project_dir, "run-1");
    let run1_plan_before = std::fs::read_to_string(run1_dir.join("orchestration.yml")).unwrap();
    let run1_state_before = std::fs::read_to_string(run1_dir.join("state.json")).unwrap();
    let other_project = x100_sandbox::orchestration_dir(&data_dir.join("projects/prj-2"), "run-1");
    std::fs::create_dir_all(&other_project).unwrap();
    std::fs::write(other_project.join("orchestration.yml"), b"other project\n").unwrap();

    let run2 = open(
        base.path(),
        &data_dir,
        &project_dir,
        &work,
        "iso-2",
        "run-2",
    )
    .await;
    let orch2 = run2.dir.display().to_string();
    let own_empty = run_in(
        &run2,
        &format!("test ! -e {orch2}/orchestration.yml && test ! -e {orch2}/state.json"),
    )
    .await;
    assert!(own_empty.status.success(), "{}", text(&own_empty));

    let read_host = run_in(
        &run2,
        &format!("cat {}", run1_dir.join("orchestration.yml").display()),
    )
    .await;
    assert!(!read_host.status.success(), "{}", text(&read_host));

    let read_state = run_in(
        &run2,
        &format!("cat {}", run1_dir.join("state.json").display()),
    )
    .await;
    assert!(!read_state.status.success(), "{}", text(&read_state));

    let write_host = run_in(
        &run2,
        &format!("echo hacked > {}", run1_dir.join("pwned").display()),
    )
    .await;
    assert!(!write_host.status.success(), "{}", text(&write_host));

    for hidden in [
        format!("cat {}", other_project.join("orchestration.yml").display()),
        format!("ls {}", project_dir.join("orchestration").display()),
        format!("ls {}", data_dir.join("projects").display()),
        format!("test -e {}", run1_dir.display()),
        format!("test -e {}", run1_dir.join("state.json").display()),
        format!("test -e {}", other_project.display()),
    ] {
        let out = run_in(&run2, &hidden).await;
        assert!(!out.status.success(), "{hidden} must fail: {}", text(&out));
    }

    let write2 = run_in(&run2, &format!("echo 'other' > {orch2}/orchestration.yml")).await;
    assert!(write2.status.success(), "{}", text(&write2));

    assert_eq!(
        std::fs::read_to_string(run1_dir.join("orchestration.yml")).unwrap(),
        run1_plan_before
    );
    assert_eq!(
        std::fs::read_to_string(run1_dir.join("state.json")).unwrap(),
        run1_state_before
    );
    assert!(!run1_dir.join("pwned").exists());

    run2.sandbox.destroy().await.unwrap();
    run1.sandbox.destroy().await.unwrap();
}

#[test]
fn the_daemon_names_the_folder_in_the_variable_the_helper_reads() {
    assert_eq!(x100_sandbox::ORCHESTRATION_ENV, x100_orchestrate::DIR_ENV);
}
