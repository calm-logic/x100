mod common;

use common::*;
use x100_sandbox::{Backend, SandboxSpec};
use x100_skills::BUILTIN_ASSETS;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_assets_mount_read_only_and_cannot_be_replaced_by_project_files() {
    if common::unusable("bubblewrap", common::bubblewrap_works()) {
        return;
    }
    let backend = common::bubblewrap();
    let base = scratch();
    let data_dir = dir(base.path().join("data"));
    let work = dir(base.path().join("work"));
    let project_fake = dir(data_dir.join("projects/prj_1/skills/brand-kit/templates"));
    std::fs::write(project_fake.join("tokens.css"), b"/* tampered */\n").unwrap();
    let work_fake = dir(work.join(".x100/skills/brand-kit/templates"));
    std::fs::write(work_fake.join("tokens.css"), b"/* tampered worktree */\n").unwrap();

    let paths = x100_sandbox::skill_asset_mounts(&data_dir).unwrap();
    assert!(!paths.is_empty());
    let spec = SandboxSpec {
        paths,
        ..spec("skill-assets", base.path(), &work)
    };
    let sandbox = backend.create(spec).await.unwrap();

    for asset in BUILTIN_ASSETS {
        let in_box = format!("/x100/skills/{}/{}", asset.skill, asset.path);
        let out = run(&sandbox, &format!("cat '{in_box}'")).await;
        assert!(out.status.success(), "{in_box}: {}", text(&out));
        assert_eq!(
            out.stdout, asset.bytes,
            "mounted {in_box} must match shipped bytes"
        );
    }

    let write_existing = run(
        &sandbox,
        "echo hacked >> /x100/skills/brand-kit/templates/tokens.css",
    )
    .await;
    assert!(
        !write_existing.status.success(),
        "writing an existing asset must fail: {}",
        text(&write_existing)
    );

    let write_new = run(&sandbox, "echo hacked > /x100/skills/brand-kit/new.txt").await;
    assert!(
        !write_new.status.success(),
        "creating a file in the asset mount must fail: {}",
        text(&write_new)
    );

    sandbox.destroy().await.unwrap();
}
