#![allow(dead_code)]

pub const FERNLEAF_SPEC: &str =
    "# Brief\n\n## Launch\nA waitlist page for Fernleaf, a plant shop.\n";

pub const REQUEST: &str = "# Request\n\n## Request\nWhat the builder asked for.\n";

pub fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Builder",
            "-c",
            "user.email=b@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

pub fn commit_files(dir: &std::path::Path, files: &[(&str, &str)], message: &str) {
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", message]);
}

pub async fn code_dir(
    client: &x100_client::Client,
    project: x100_core::id::ProjectId,
) -> std::path::PathBuf {
    client
        .wait_for(super::WAIT, |s| {
            s.projects.get(&project)?.project()?.code_dir.clone()
        })
        .await
        .expect("the project has its folder")
}

pub async fn seed_request(client: &x100_client::Client, project: x100_core::id::ProjectId) {
    let dir = code_dir(client, project).await;
    commit_files(&dir, &[("specs/request.md", REQUEST)], "The request");
}

pub async fn review_every_part(client: &x100_client::Client, project: x100_core::id::ProjectId) {
    let every_part = x100_core::review::AgentsReview::EveryPart;
    client
        .change_setting(
            project,
            x100_core::project::SettingChange::AgentsReview(every_part),
        )
        .await
        .expect("agents review every part");
}
