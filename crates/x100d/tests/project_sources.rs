mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::*;
use x100_proto::{ErrorCode, GitHubMethod, Integration, ProjectSource, RepositoryProvider};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_folder_is_named_by_its_request_or_its_metadata() {
    let env = Env::new();
    let _daemon = env.spawn();
    let client = env.client().await;
    let folder = env.dir.path().join("inferred-folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        folder.join("Cargo.toml"),
        "[package]\nname = \"metadata-name\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let explicit = env.dir.path().join("explicit-folder");
    std::fs::create_dir(&explicit).unwrap();
    std::fs::write(
        explicit.join("Cargo.toml"),
        "[package]\nname = \"metadata-name\"\n",
    )
    .unwrap();

    let inferred = client
        .create_project(ProjectSource::Local {
            path: folder.display().to_string(),
            name: None,
        })
        .await
        .unwrap();
    let named = client
        .create_project(ProjectSource::Local {
            path: explicit.display().to_string(),
            name: Some("Asked For".into()),
        })
        .await
        .unwrap();
    for (id, name) in [(inferred, "metadata-name"), (named, "Asked For")] {
        let state = caught_up(&client, id).await;
        assert_eq!(state.project().unwrap().name(), name);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    case "${0##*/}:$3" in
      gh:https://github.com/group/project.git|glab:https://gitlab.com/group/project.git|glab:https://gitlab.com/group/sub/nested.git)
        exec git clone "$LOCAL_BARE" "$4" ;;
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
    let nested_gitlab = ProjectSource::Repository {
        provider: RepositoryProvider::GitLab,
        owner: "group/sub".into(),
        repo: "nested".into(),
    };
    for source in [&github, &gitlab, &nested_gitlab] {
        let err = client.create_project(source.clone()).await.unwrap_err();
        assert!(err.to_string().contains("setup required"), "{err}");
    }
    let before = client.list_integrations().await.unwrap().gitlab;
    assert!(before.logged_in && !before.connected);
    client.connect_gitlab().await.unwrap();
    assert!(client.list_integrations().await.unwrap().gitlab.connected);
    client.connect_github(GitHubMethod::LocalGh).await.unwrap();
    for (source, name, expected) in [
        (
            ProjectSource::New {
                name: "Empty".into(),
            },
            "Empty",
            env.projects_root().join("empty"),
        ),
        (
            ProjectSource::Local {
                path: local.display().to_string(),
                name: None,
            },
            "local",
            local.clone(),
        ),
        (github, "project", env.projects_root().join("project")),
        (
            gitlab.clone(),
            "project",
            env.projects_root().join("project-2"),
        ),
        (nested_gitlab, "nested", env.projects_root().join("nested")),
    ] {
        let cloned = matches!(source, ProjectSource::Repository { .. });
        let id = client.create_project(source).await.unwrap();
        let state = client
            .request(x100_proto::GetProject { project: id })
            .await
            .unwrap();
        let project = state.project().unwrap();
        assert_eq!(project.name(), name);
        assert_eq!(project.code_dir.as_ref(), Some(&expected));
        assert_eq!(state.leases().count(), 0);
        assert_eq!(state.tasks().count(), 0);
        assert_eq!(git(&expected, &["rev-list", "--count", "HEAD"]), "1");
        if expected == local {
            assert_eq!(git(&expected, &["show", "HEAD:README"]), "source");
        } else if cloned {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_folder_commits_eligible_files_and_keeps_ignored_files_untracked() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let local = env.dir.path().join("local");
    std::fs::create_dir(&local).unwrap();
    std::fs::write(local.join(".gitignore"), "ignored.txt\n").unwrap();
    std::fs::write(local.join("ignored.txt"), "local data").unwrap();
    std::fs::write(local.join("README"), "eligible").unwrap();

    let id = client
        .create_project(ProjectSource::Local {
            path: local.display().to_string(),
            name: None,
        })
        .await
        .unwrap();
    let state = caught_up(&client, id).await;
    assert_eq!(state.project().unwrap().code_dir.as_ref(), Some(&local));
    assert_eq!(git(&local, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(
        git(&local, &["ls-tree", "--name-only", "-r", "HEAD"]),
        ".gitignore\nREADME"
    );
    assert_eq!(git(&local, &["show", "HEAD:README"]), "eligible");
    assert_eq!(
        std::fs::read_to_string(local.join("ignored.txt")).unwrap(),
        "local data"
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_repository_keeps_its_branch_and_existing_history() {
    let env = Env::new();
    let local = env.dir.path().join("local");
    std::fs::create_dir(&local).unwrap();
    git(&local, &["init", "-b", "existing"]);
    for content in ["first", "second"] {
        std::fs::write(local.join("README"), content).unwrap();
        git(&local, &["add", "README"]);
        git(
            &local,
            &[
                "-c",
                "user.name=Builder",
                "-c",
                "user.email=b@example.invalid",
                "commit",
                "-m",
                content,
            ],
        );
    }
    let history = git(&local, &["rev-list", "HEAD"]);

    let mut daemon = env.spawn();
    let client = env.client().await;
    let id = client
        .create_project(ProjectSource::Local {
            path: local.display().to_string(),
            name: None,
        })
        .await
        .unwrap();
    let state = caught_up(&client, id).await;
    assert_eq!(state.project().unwrap().code_dir.as_ref(), Some(&local));
    assert_eq!(git(&local, &["branch", "--show-current"]), "existing");
    assert_eq!(git(&local, &["rev-list", "HEAD"]), history);
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn creation_without_a_harness_is_unavailable_before_preparing_the_source() {
    let env = Env::new();
    std::fs::remove_file(env.scripts.join("fake.toml")).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let err = client
        .create_project(ProjectSource::New {
            name: "Empty".into(),
        })
        .await
        .unwrap_err();
    let x100_client::ClientError::Rpc(err) = err else {
        panic!("expected a protocol error, got {err}");
    };
    assert_eq!(err.code, ErrorCode::Unavailable);
    assert!(err.message.contains("no harness is available"), "{err}");
    assert!(!env.projects_root().exists());
    daemon.terminate();
}
