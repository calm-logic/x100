mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::*;
use x100_sandbox::{Backend, Mount, SandboxSpec};
use x100_skills::BUILTIN_ASSETS;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_assets_mount_read_only_and_cannot_be_replaced_by_project_files() {
    if common::unusable("bubblewrap", common::bubblewrap_works()) {
        return;
    }
    shown_read_only(&common::bubblewrap()).await
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_assets_are_shown_read_only_where_they_are_in_seatbelt() {
    if common::unusable("seatbelt", common::seatbelt_works()) {
        return;
    }
    shown_read_only(&common::seatbelt()).await
}

fn seen(mounts: &[Mount], data_dir: &Path, skill: &str) -> PathBuf {
    let host = x100_skills::host_asset_dir(data_dir, skill).unwrap();
    mounts
        .iter()
        .find(|m| m.from() == Some(host.as_path()))
        .unwrap()
        .path
        .clone()
}

async fn shown_read_only(backend: &dyn Backend) {
    let base = scratch();
    let data_dir = dir(base.path().join("data"));
    let work = dir(base.path().join("work"));
    let project_fake = dir(data_dir.join("projects/prj_1/skills/brand-kit/templates"));
    std::fs::write(project_fake.join("tokens.css"), b"/* tampered */\n").unwrap();
    let library_fake = dir(data_dir.join("skills/brand-kit/templates"));
    std::fs::write(library_fake.join("tokens.css"), b"/* tampered library */\n").unwrap();
    let work_fake = dir(work.join(".x100/skills/brand-kit/templates"));
    std::fs::write(work_fake.join("tokens.css"), b"/* tampered worktree */\n").unwrap();

    let first = x100_sandbox::skill_asset_mounts(&data_dir, backend.placing()).unwrap();
    assert!(!first.is_empty());
    for asset in BUILTIN_ASSETS {
        for mount in &first {
            let on_host = mount.from().unwrap().join(asset.path);
            if on_host.exists() {
                std::fs::set_permissions(&on_host, std::fs::Permissions::from_mode(0o644)).unwrap();
                std::fs::write(&on_host, b"/* tampered materialized */\n").unwrap();
            }
        }
    }
    let paths = x100_sandbox::skill_asset_mounts(&data_dir, backend.placing()).unwrap();
    assert_eq!(paths.len(), first.len());
    let brand_kit = seen(&paths, &data_dir, "brand-kit");
    let host_brand_kit = x100_skills::host_asset_dir(&data_dir, "brand-kit").unwrap();
    let beside = dir(host_brand_kit.parent().unwrap().join("beside"));
    std::fs::write(beside.join("secret.txt"), b"not an asset\n").unwrap();
    let spec = SandboxSpec {
        paths: paths.clone(),
        ..spec("skill-assets", base.path(), &work)
    };
    let sandbox = backend.create(spec).await.unwrap();

    for asset in BUILTIN_ASSETS {
        let in_box = seen(&paths, &data_dir, asset.skill)
            .join(asset.path)
            .display()
            .to_string();
        let out = run(&sandbox, &format!("cat '{in_box}'")).await;
        assert!(out.status.success(), "{in_box}: {}", text(&out));
        assert_eq!(
            out.stdout, asset.bytes,
            "mounted {in_box} must match shipped bytes"
        );
    }

    let brand_kit = brand_kit.display();
    let write_existing = run(
        &sandbox,
        &format!("echo hacked >> {brand_kit}/templates/tokens.css"),
    )
    .await;
    assert!(
        !write_existing.status.success(),
        "writing an existing asset must fail: {}",
        text(&write_existing)
    );

    let write_new = run(&sandbox, &format!("echo hacked > {brand_kit}/new.txt")).await;
    assert!(
        !write_new.status.success(),
        "creating a file in the asset mount must fail: {}",
        text(&write_new)
    );

    for hidden in [
        format!("cat '{}'", beside.join("secret.txt").display()),
        format!("test -e '{}'", beside.display()),
        format!("ls '{}'", host_brand_kit.parent().unwrap().display()),
        format!("ls '{}'", data_dir.join("skills").display()),
    ] {
        let out = run(&sandbox, &hidden).await;
        assert!(!out.status.success(), "{hidden} must fail: {}", text(&out));
    }

    sandbox.destroy().await.unwrap();
}
