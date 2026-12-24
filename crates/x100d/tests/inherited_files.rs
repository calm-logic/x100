mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::*;

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "LOOK" }
repeat = true
steps = [
  { run = "(cat <&9) > nine.txt 2>/dev/null; (cat <&57) > fifty-seven.txt 2>/dev/null; (echo written >&8) 2>/dev/null; echo looked > looked.txt" },
  { text = "looked" },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn starter(at: &Path, kept: &Path, open: &Path) {
    let script = format!(
        "#!/bin/bash\nexec 8>>'{open}' 9<'{kept}' 57<'{kept}'\nexec '{daemon}' \"$@\"\n",
        open = open.display(),
        kept = kept.display(),
        daemon = env!("CARGO_BIN_EXE_x100d"),
    );
    std::fs::write(at, script).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_gets_no_file_the_daemon_was_started_with() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let (kept, open) = (outside.path().join("kept"), outside.path().join("open"));
    std::fs::write(&kept, "the starter's\n").unwrap();
    std::fs::write(&open, "").unwrap();
    let start = outside.path().join("start");
    starter(&start, &kept, &open);
    let fake = Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"));
    let mut daemon = DaemonProc::spawn_program(&start, env.daemon_args(fake));
    let client = env.client().await;
    let project = create_project(&client, &env, "files").await;
    client
        .send_chat(project, "LOOK", vec![], None)
        .await
        .unwrap();
    let lead = until(&client, project, "the agent looked", |p| {
        p.messages()
            .any(|m| m.message.body == "looked")
            .then(|| p.project().unwrap().lead)
    })
    .await;
    let worktree = x100_store::Git::new(env.project_dir("files")).worktree_path(lead);
    let read = |name: &str| std::fs::read_to_string(worktree.join(name)).unwrap();
    assert_eq!(read("looked.txt"), "looked\n");
    assert_eq!(read("nine.txt"), "", "file 9 reached the agent");
    assert_eq!(read("fifty-seven.txt"), "", "file 57 reached the agent");
    assert_eq!(
        std::fs::read_to_string(&open).unwrap(),
        "",
        "the agent wrote through file 8"
    );
    daemon.terminate();
}
