//! Project creation through the daemon, with both provider CLIs confined to a local bare repository.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::*;
use x100_proto::{GitHubMethod, Integration, ProjectSource, RepositoryProvider};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} failed");
    String::from_utf8(out.stdout).unwrap().trim().into()
}

#[tokio::test(flavor = "multi_thread")]
async fn sources_are_ready_on_return_and_creation_spends_no_turn() {
    let env = Env::new();
    let bin = env.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let bare = env.dir.path().join("remote.git");
    let seed = env.dir.path().join("seed");
    std::fs::create_dir(&seed).unwrap();
    git(&seed, &["init", "-b", "main"]);
    git(
        &seed,
        &[
            "-c",
            "user.name=Builder",
            "-c",
            "user.email=b@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "source",
        ],
    );
    git(&seed, &["clone", "--bare", ".", bare.to_str().unwrap()]);
    for name in ["gh", "glab"] {
        let cli = bin.join(name);
        std::fs::write(&cli, r#"#!/bin/sh
case "$1 $2" in
  "auth status") test ! -e "$LOCAL_BARE/signed-out"; exit $? ;;
  "api user") echo builder ;;
  "repo clone")
    case "$3" in
      https://github.com/group/project.git|https://gitlab.com/group/project.git) exec git clone "$LOCAL_BARE" "$4" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
"#).unwrap();
        std::fs::set_permissions(cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let paths = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[
            ("PATH", paths.to_string_lossy().into_owned()),
            ("LOCAL_BARE", bare.display().to_string()),
            (x100d::GLAB_ENV, "glab".into()),
            (x100d::GH_ENV, "gh".into()),
        ],
    );
    let client = env.client().await;
    let local = env.dir.path().join("local");
    std::fs::create_dir(&local).unwrap();
    std::fs::write(local.join("README"), "source").unwrap();
    let github = ProjectSource::Repository {
        provider: RepositoryProvider::GitHub,
        owner: "group".into(),
        repo: "project".into(),
    };
    let gitlab = ProjectSource::Repository {
        provider: RepositoryProvider::GitLab,
        owner: "group".into(),
        repo: "project".into(),
    };
    for source in [&github, &gitlab] {
        let err = client.create_project(source.clone()).await.unwrap_err();
        assert!(err.to_string().contains("setup required"), "{err}");
    }
    let before = client.list_integrations().await.unwrap().gitlab;
    assert!(before.logged_in && !before.connected);
    client.connect_gitlab().await.unwrap();
    assert!(client.list_integrations().await.unwrap().gitlab.connected);
    client.connect_github(GitHubMethod::LocalGh).await.unwrap();
    for (source, expected) in [
        (
            ProjectSource::New {
                name: "Empty".into(),
            },
            env.projects_root().join("empty"),
        ),
        (
            ProjectSource::Local {
                path: local.display().to_string(),
            },
            local.clone(),
        ),
        (github, env.projects_root().join("project")),
        (gitlab.clone(), env.projects_root().join("project-2")),
    ] {
        let id = client.create_project(source).await.unwrap();
        let state = client
            .request(x100_proto::GetProject { project: id })
            .await
            .unwrap();
        assert_eq!(state.project().unwrap().code_dir.as_ref(), Some(&expected));
        assert_eq!(state.drivers().count(), 0);
        assert_eq!(state.tasks().count(), 0);
        assert_eq!(git(&expected, &["rev-list", "--count", "HEAD"]), "1");
        if expected == local {
            assert_eq!(git(&expected, &["show", "HEAD:README"]), "source");
        } else if expected
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("project")
        {
            assert_eq!(
                git(&expected, &["rev-parse", "HEAD"]),
                git(&seed, &["rev-parse", "HEAD"])
            );
        }
    }
    std::fs::write(bare.join("signed-out"), "").unwrap();
    let signed_out = client.list_integrations().await.unwrap().gitlab;
    assert!(!signed_out.logged_in && !signed_out.connected);
    assert!(
        client
            .create_project(gitlab.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("glab auth login")
    );
    std::fs::remove_file(bare.join("signed-out")).unwrap();
    client
        .disconnect_integration(Integration::GitLab)
        .await
        .unwrap();
    assert!(
        client
            .create_project(gitlab)
            .await
            .unwrap_err()
            .to_string()
            .contains("glab auth login")
    );
    daemon.terminate();
}
