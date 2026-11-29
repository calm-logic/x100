//! The build slots' folder, through the daemon as a child process: every sandbox shows its slot
//! files read-only, so `daemon.set_setting` refuses one that would show more than a folder of its
//! own, each in the daemon's own words, and takes a folder of the builder's own.

mod common;

use std::path::{Path, PathBuf};

use common::{DaemonProc, Env, WAIT, create_project};
use x100_client::{Client, ClientError};
use x100_core::settings::DaemonSetting;
use x100_proto::{ErrorCode, SetDaemonSetting};

async fn set(client: &Client, dir: &Path) -> Result<(), String> {
    match client
        .request(SetDaemonSetting {
            setting: DaemonSetting::BuildSlotsDir(Some(dir.to_path_buf())),
        })
        .await
    {
        Ok(_) => Ok(()),
        Err(ClientError::Rpc(e)) => {
            assert_eq!(e.code, ErrorCode::Rejected, "{e:?}");
            Err(e.message)
        }
        Err(e) => panic!("{e:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slots_folder_that_would_show_more_than_its_own_is_refused() {
    let env = Env::new();
    let root = env.dir.path().canonicalize().unwrap();
    // A stand-in for the builder's home, with a credential location in it.
    let home = root.join("builder");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join(".cache/cargo-slots")).unwrap();
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", home.display().to_string())],
    );
    let client = env.client().await;
    create_project(&client, &env, "fernleaf").await;
    let code = PathBuf::from(env.project_dir("fernleaf"))
        .canonicalize()
        .unwrap();
    std::fs::create_dir_all(code.join(".x100/worktrees/agt_x")).unwrap();
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join(".git/slots")).unwrap();
    std::fs::create_dir_all(elsewhere.join("real")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("real"), elsewhere.join("link")).unwrap();
    std::fs::write(elsewhere.join("a-file"), "").unwrap();
    std::fs::create_dir_all(env.data.join("mine")).unwrap();
    let data = env.data.canonicalize().unwrap();

    let refusals: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("slots"), "must be an absolute path"),
        (elsewhere.join("missing"), "does not exist"),
        (elsewhere.join("a-file"), "is not a folder"),
        (elsewhere.join("link"), "is a link"),
        (elsewhere.join("link/../real"), "reached through a link"),
        (PathBuf::from("/"), "is too broad"),
        (PathBuf::from("/tmp"), "is too broad"),
        (elsewhere.join(".git/slots"), "is inside a git directory"),
        (home.clone(), "would show your home"),
        (root.clone(), "would show your home"),
        (home.join(".ssh"), "would show"),
        (data.join("mine"), "x100's own data"),
        (data.clone(), "x100's own data"),
        (code.clone(), "would show the project"),
        (code.join(".x100/worktrees/agt_x"), "would show the project"),
    ];
    for (dir, said) in &refusals {
        let why = set(&client, dir)
            .await
            .expect_err(&format!("{} is refused", dir.display()));
        assert!(
            why.contains(said),
            "{}: {why:?} does not say {said:?}",
            dir.display()
        );
    }
    let ssh = set(&client, &home.join(".ssh")).await.unwrap_err();
    assert!(ssh.contains(".ssh"), "{ssh}");

    // A folder of the builder's own, in the home, is taken, and nothing refused was.
    set(&client, &home.join(".cache/cargo-slots"))
        .await
        .unwrap();
    let now = client
        .wait_for(WAIT, |s| s.daemon.settings().build_slots_dir.clone())
        .await
        .expect("the setting is taken");
    assert_eq!(now, home.join(".cache/cargo-slots"));
    daemon.terminate();
}
