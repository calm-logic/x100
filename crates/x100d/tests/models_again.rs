mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use x100_client::Client;
use x100_core::harness::HarnessKind;
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

const ANSWER: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"x100_models","response":{"models":[{"value":"opus","resolvedModel":"claude-opus-9-9","supportedEffortLevels":["low","high"]}]}}}"#;

fn claude_that_answers_once(dir: &Path, ready: &Path) {
    program::write_program(
        &dir.join("claude"),
        &format!(
            "#!/bin/sh\nread -r asked\n[ -e '{}' ] && printf '%s\\n' '{ANSWER}'\n",
            ready.display()
        ),
    );
}

async fn claude_models(client: &Client, offered: impl Fn(&[String]) -> bool) -> Vec<String> {
    client
        .wait_for(HUNG, |s| {
            let claude = s
                .daemon
                .harnesses()
                .find(|h| h.kind == HarnessKind::ClaudeCode)?;
            let models: Vec<String> = claude.models.iter().map(|m| m.model.0.clone()).collect();
            offered(&models).then_some(models)
        })
        .await
        .expect("the daemon offers Claude Code's models")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_was_silent_at_the_start_has_its_models_offered_without_a_restart() {
    let env = Env::new();
    let bin = env.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for tool in ["sh", "git"] {
        let real = available::installed(tool).expect("a tool every test machine has");
        std::os::unix::fs::symlink(real, bin.join(tool)).unwrap();
    }
    let ready = env.dir.path().join("ready");
    claude_that_answers_once(&bin, &ready);
    let args = vec![
        "--data-dir".into(),
        env.data.clone().into_os_string(),
        "--projects-root".into(),
        env.projects_root().into_os_string(),
    ];
    let mut daemon = DaemonProc::spawn_in(
        args,
        &[
            ("PATH".into(), bin.display().to_string()),
            ("HOME".into(), env.dir.path().display().to_string()),
        ],
    );
    let client = daemon.client(&env).await;
    client
        .request(SetDaemonSetting {
            setting: DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .expect("a sandbox's own programs are not on this search path");

    let built_in = claude_models(&client, |models| !models.is_empty()).await;
    assert!(
        built_in.contains(&"claude-opus-5-6".to_owned()),
        "{built_in:?}"
    );
    assert!(!built_in.contains(&"claude-opus-9-9".to_owned()));

    std::fs::write(&ready, "").unwrap();
    let own = claude_models(&client, |models| models == ["claude-opus-9-9"]).await;
    assert_eq!(own, ["claude-opus-9-9"]);
    drop(client);
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_stops_at_once_while_it_waits_for_a_silent_program() {
    let env = Env::new();
    let bin = env.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for tool in ["sh", "git", "sleep"] {
        let real = available::installed(tool).expect("a tool every test machine has");
        std::os::unix::fs::symlink(real, bin.join(tool)).unwrap();
    }
    let asked = env.dir.path().join("asked");
    program::write_program(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\n[ -e '{0}' ] || {{ : >'{0}'; exit; }}\necho $$ >'{0}-pid'\nexec sleep 300\n",
            asked.display()
        ),
    );
    let args = vec![
        "--data-dir".into(),
        env.data.clone().into_os_string(),
        "--projects-root".into(),
        env.projects_root().into_os_string(),
    ];
    let mut daemon = DaemonProc::spawn_in(
        args,
        &[
            ("PATH".into(), bin.display().to_string()),
            ("HOME".into(), env.dir.path().display().to_string()),
        ],
    );
    let again = env.dir.path().join("asked-pid");
    let hung = std::time::Instant::now() + HUNG;
    let pid: u32 = loop {
        let written = std::fs::read_to_string(&again).unwrap_or_default();
        if let Ok(pid) = written.trim().parse() {
            break pid;
        }
        assert!(std::time::Instant::now() < hung, "it was never asked again");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let stopping = std::time::Instant::now();
    daemon.terminate();
    assert!(
        stopping.elapsed() < Duration::from_secs(5),
        "it took {:?} to stop",
        stopping.elapsed()
    );
    assert!(!running(pid), "the program it asked is ended too");
}
