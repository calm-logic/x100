//! GitLab access through the builder's authenticated glab installation.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

pub const SETUP_REQUIRED: &str =
    "GitLab setup required. Run glab auth login for gitlab.com and connect GitLab in Settings.";

fn glab(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env("GITLAB_HOST", "gitlab.com")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

pub async fn logged_in(program: &Path) -> bool {
    let status = glab(program)
        .args(["auth", "status", "--hostname", "gitlab.com"])
        .status();
    matches!(tokio::time::timeout(Duration::from_secs(10), status).await, Ok(Ok(status)) if status.success())
}

pub async fn clone(
    program: &Path,
    owner: &str,
    repo: &str,
    destination: &Path,
) -> Result<(), String> {
    let valid = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    if !owner.split('/').all(valid) || !valid(repo) || !destination.is_absolute() {
        return Err(
            "A GitLab clone needs a namespace, repository name and absolute folder.".into(),
        );
    }
    let url = format!("https://gitlab.com/{owner}/{repo}.git");
    let status = glab(program)
        .args(["repo", "clone", &url])
        .arg(destination)
        .status();
    match tokio::time::timeout(Duration::from_secs(120), status).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Err(_) => Err("The GitLab clone timed out.".into()),
        _ => Err("GitLab clone failed. Check the repository name and access.".into()),
    }
}
