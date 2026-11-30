//! Each test process gets its own daemon-side CLI overrides.
#![cfg(unix)]
#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};
use x100_core::forge::*;
use x100_integrations::forge::ForgeClient;

#[test]
fn github_contract() {
    run(Forge::GitHub)
}
#[test]
fn gitlab_contract() {
    run(Forge::GitLab)
}

fn run(forge: Forge) {
    if available::installed("python3").is_none() {
        return;
    }
    let env = match forge {
        Forge::GitHub => "X100_GH",
        Forge::GitLab => "X100_GLAB",
    };
    if std::env::var_os("X100_FORGE_TEST_CHILD").is_some() {
        exercise(forge);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("cli");
    fs::write(&bin, include_str!("forge_cli.py")).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            if forge == Forge::GitHub {
                "github_contract"
            } else {
                "gitlab_contract"
            },
        ])
        .env(env, bin)
        .env("X100_FORGE_TEST_CHILD", dir.path())
        .status()
        .unwrap();
    assert!(status.success())
}

#[tokio::main(flavor = "current_thread")]
async fn exercise(forge: Forge) {
    let dir = std::path::PathBuf::from(std::env::var_os("X100_FORGE_TEST_CHILD").unwrap());
    let set = |s: &str| fs::write(dir.join("mode"), s).unwrap();
    let client = ForgeClient::default();
    let r = ForgeRepository::new(forge, "forge.test", &["owner".into()], "example").unwrap();
    assert!(ForgeRepository::new(forge, "bad@forge.test", &["owner".into()], "example").is_err());
    let refs = ReviewRefs {
        head: "team/work".into(),
        target: "main".into(),
    };
    set("normal");
    assert_eq!(client.account(forge, r.host()).await.unwrap(), "owner");
    assert_eq!(client.lookup(&r).await.unwrap(), r);
    assert_eq!(client.lookup_private(&r).await.unwrap(), r);
    assert_eq!(client.create_private(&r).await.unwrap(), r);
    set("public");
    assert_eq!(client.lookup(&r).await.unwrap(), r);
    assert_eq!(client.lookup_private(&r).await, Err(ForgeError::Conflict));
    set("visibility_unknown");
    assert_eq!(client.lookup(&r).await.unwrap(), r);
    assert_eq!(
        client.lookup_private(&r).await,
        Err(ForgeError::Indeterminate)
    );
    set("normal");
    assert_eq!(client.find(&r, &refs).await.unwrap(), None);
    set("duplicates");
    assert_eq!(client.find(&r, &refs).await, Err(ForgeError::Ambiguous));
    let body = "review text\n  /merge\n/close";
    set("normal");
    let p = client.open(&r, &refs, "title", body).await.unwrap();
    assert_eq!(p.status, ReviewStatus::Open);
    assert_eq!(p.updated_at.as_millis(), 1704067200000);
    assert_eq!(p.title, "Review");
    for (mode, status) in [
        ("draft", ReviewStatus::Draft),
        ("changes", ReviewStatus::ChangesRequested),
        ("approved", ReviewStatus::Approved),
    ] {
        set(mode);
        assert_eq!(client.read(&r, &refs, 1).await.unwrap().status, status);
    }
    set("retarget");
    assert_eq!(client.read(&r, &refs, 1).await, Err(ForgeError::Conflict));
    set("target_moved");
    assert_eq!(client.merge(&p).await, Err(ForgeError::Conflict));
    set("normal");
    client.update(&p, "updated", body).await.unwrap();
    let at = InlineLocation {
        old_path: "src/a".into(),
        new_path: "src/a".into(),
        side: Side::New,
        line: 23,
    };
    client
        .review(&p, Verdict::Comment, body, Some(&at))
        .await
        .unwrap();
    assert_eq!(
        client.review(&p, Verdict::Approve, "", None).await,
        Err(ForgeError::Forbidden)
    );
    set("eligible");
    client.review(&p, Verdict::Approve, "", None).await.unwrap();
    if forge == Forge::GitLab {
        assert_eq!(
            client
                .review(&p, Verdict::RequestChanges, "changes", None)
                .await,
            Err(ForgeError::Unsupported)
        );
    } else {
        client
            .review(&p, Verdict::RequestChanges, "changes", None)
            .await
            .unwrap();
    }
    assert_eq!(client.merge(&p).await.unwrap().status, ReviewStatus::Merged);
    set("normal");
    assert_eq!(client.close(&p).await.unwrap().status, ReviewStatus::Closed);
    set("auth");
    assert_eq!(client.lookup(&r).await, Err(ForgeError::Authentication));
    let requests = fs::read_to_string(dir.join("writes")).unwrap();
    let calls: Vec<serde_json::Value> = requests
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let merge: Vec<_> = calls
        .iter()
        .filter(|v| v["path"].as_str().unwrap().ends_with("/merge"))
        .collect();
    assert_eq!(merge.len(), 1);
    assert_eq!(merge[0]["body"]["sha"], "a".repeat(40));
    if forge == Forge::GitLab {
        assert_eq!(
            calls
                .iter()
                .filter(|v| v["body"]["description"] == "review text\n  &#47;merge\n&#47;close")
                .count(),
            2
        );
        let inline = calls
            .iter()
            .find(|v| !v["body"]["position"].is_null())
            .unwrap();
        assert_eq!(
            inline["body"]["body"],
            "review text\n  &#47;merge\n&#47;close"
        );
        assert_eq!(
            inline["body"]["position"],
            json!({"position_type":"text","base_sha":"c".repeat(40),"start_sha":"b".repeat(40),"head_sha":"a".repeat(40),"old_path":"src/a","new_path":"src/a","new_line":23})
        );
    } else {
        let inline = calls
            .iter()
            .find(|v| v["body"]["comments"].is_array())
            .unwrap();
        assert_eq!(inline["body"]["commit_id"], "a".repeat(40));
        assert_eq!(inline["body"]["comments"][0]["body"], body);
    }
}
