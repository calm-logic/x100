use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use x100_core::integration::GitHubWay;
use x100_proto::{ProjectSource, RepositoryProvider};

use super::{Hub, existing_folder, naming};

pub(super) async fn prepare(hub: &Hub, source: ProjectSource) -> Result<(String, PathBuf), String> {
    if let ProjectSource::Local { path, name } = source {
        let dir = existing_folder(hub, Path::new(&path))?;
        let name = match name.map(|n| n.trim().to_owned()) {
            Some(name) if name.is_empty() => return Err("Give the project a name".into()),
            Some(name) => name,
            None => naming::infer(&dir).ok_or("Choose a named folder")?,
        };
        return Ok((name, dir));
    }
    let settings = hub.log.with_state(|d| d.settings().clone());
    let root = settings
        .projects_root
        .as_deref()
        .unwrap_or(&hub.config.projects_root);
    match source {
        ProjectSource::New { name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err("Give the project a name".into());
            }
            Ok((name.to_owned(), reserve(root, name)?))
        }
        ProjectSource::Repository {
            provider,
            owner,
            repo,
        } => {
            let valid = |part: &str| {
                !part.is_empty()
                    && part != "."
                    && part != ".."
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            };
            if !valid(&repo)
                || !owner.split('/').all(valid)
                || (provider == RepositoryProvider::GitHub && owner.contains('/'))
            {
                return Err("Enter a repository as owner/repo".into());
            }
            match provider {
                RepositoryProvider::GitHub if !settings.github.is_some_and(|c| c.way == GitHubWay::LocalGh) || !hub.integrations.gh.logged_in().await => return Err("GitHub setup required. Run gh auth login and connect local gh in Settings.".into()),
                RepositoryProvider::GitLab if !settings.gitlab || !x100_integrations::gitlab::logged_in(&hub.config.glab).await => return Err(x100_integrations::gitlab::SETUP_REQUIRED.into()),
                _ => {}
            }
            let dir = reserve(root, &repo)?;
            let result = match provider {
                RepositoryProvider::GitLab => {
                    x100_integrations::gitlab::clone(&hub.config.glab, &owner, &repo, &dir).await
                }
                RepositoryProvider::GitHub => {
                    let status = tokio::process::Command::new(&hub.config.gh)
                        .args([
                            "repo",
                            "clone",
                            &format!("https://github.com/{owner}/{repo}.git"),
                        ])
                        .arg(&dir)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .kill_on_drop(true)
                        .status();
                    if matches!(tokio::time::timeout(Duration::from_secs(120), status).await, Ok(Ok(status)) if status.success())
                    {
                        Ok(())
                    } else {
                        Err("GitHub clone failed. Check the repository name and access.".into())
                    }
                }
            };
            if let Err(e) = result {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
            Ok((repo, dir))
        }
        ProjectSource::Local { .. } => unreachable!(),
    }
}

fn reserve(root: &Path, name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let base = slug(name);
    for number in 1u64.. {
        let dir = root.join(if number == 1 {
            base.clone()
        } else {
            format!("{base}-{number}")
        });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    unreachable!()
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "project".to_owned()
    } else {
        out.to_owned()
    }
}
