pub mod api;
pub mod github;
pub mod gitlab;
pub mod homebox;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use x100_core::integration::{
    DEFAULT_ENVIRONMENT, GitHubConnection, GitHubWay, HomeboxConnection, HomeboxLink,
};
use x100_core::project::SettingChange;
use x100_core::settings::DaemonSettings;
use x100_vault::Proxy;

use api::Endpoint;
use homebox::deploy::Watch;
pub use homebox::deploy::{Deployed, Timing};
use homebox::{Homebox, Project};

pub use github::GitHubCli;
pub use homebox::local::LocalHomebox;

pub const NO_GITHUB: &str = "GitHub is not connected, so the project's repository stays on this \
     machine and Homebox, which deploys only from a hosted repository, cannot deploy it. The \
     builder can connect GitHub in Settings, under Integrations.";

pub const NO_HOMEBOX: &str = "Homebox is not connected. The builder can connect it in Settings, \
     under Integrations.";

pub const NO_REMOTE_REPO: &str = "remote repository is off for this project: enable \
     `remote_repo` first (via `update_project_settings` or in Project Settings), which creates a \
     private GitHub repository and enables auto-pull-and-push before cloud deployment.";

pub(crate) const OAUTH_NO_PUSH: &str = "GitHub is connected through its OAuth app, and pushing with \
     that token is not built yet: the value would have to leave the vault for git. Connect \
     GitHub with the local gh instead.";

pub struct Integrations {
    pub proxy: Proxy,
    pub local: Arc<dyn LocalHomebox>,
    pub gh: Arc<dyn GitHubCli>,
    pub timing: Timing,
    pub github_client_id: Option<String>,
    deploying: Mutex<HashSet<PathBuf>>,
}

struct Deploying<'a> {
    of: &'a Mutex<HashSet<PathBuf>>,
    dir: PathBuf,
}

impl Drop for Deploying<'_> {
    fn drop(&mut self) {
        self.of.lock().expect("deploying lock").remove(&self.dir);
    }
}

#[async_trait]
pub trait Record: Send + Sync {
    async fn record(&self, change: SettingChange) -> Result<(), String>;
}

#[derive(Debug, Clone)]
pub struct ProjectAt {
    pub code_dir: PathBuf,
    pub repo_name: String,
    pub homebox: Option<HomeboxLink>,
    pub repository: Option<String>,
}

impl ProjectAt {
    pub fn new(
        code_dir: &Path,
        homebox: Option<HomeboxLink>,
        repository: Option<String>,
    ) -> ProjectAt {
        ProjectAt {
            repo_name: code_dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".into()),
            code_dir: code_dir.to_owned(),
            homebox,
            repository,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLocal {
    pub address: String,
}

impl Integrations {
    pub fn new(
        proxy: Proxy,
        local: Arc<dyn LocalHomebox>,
        gh: Arc<dyn GitHubCli>,
        timing: Timing,
        github_client_id: Option<String>,
    ) -> Integrations {
        Integrations {
            proxy,
            local,
            gh,
            timing,
            github_client_id,
            deploying: Mutex::new(HashSet::new()),
        }
    }

    pub fn can_enable_remote_repo(settings: &DaemonSettings) -> Result<(), String> {
        local_gh(settings).map(drop)
    }

    pub fn can_deploy(settings: &DaemonSettings) -> Result<(), String> {
        settings.homebox.as_ref().ok_or(NO_HOMEBOX)?;
        local_gh(settings).map(drop)
    }

    pub fn endpoint(&self, conn: &HomeboxConnection) -> Result<Endpoint, String> {
        let at = Endpoint::parse(&conn.address)?.with(conn.credential);
        Ok(self.endpoint_at(at))
    }

    pub fn endpoint_at(&self, at: Endpoint) -> Endpoint {
        if let Some(port) = at.loopback_port() {
            self.proxy.open_loopback(port);
        }
        at
    }

    pub fn homebox<'a>(&'a self, at: &'a Endpoint) -> Homebox<'a> {
        Homebox {
            proxy: &self.proxy,
            at,
        }
    }

    pub async fn find_local(&self) -> Option<FoundLocal> {
        let port = self.local.port().await?;
        let at = Endpoint::parse(&format!("http://127.0.0.1:{port}")).ok()?;
        self.proxy.open_loopback(port);
        let healthy = api::get(&self.proxy, &at, "/api/healthz")
            .await
            .is_ok_and(|v| v.get("ok") == Some(&serde_json::Value::Bool(true)));
        let titled = healthy
            && api::get(&self.proxy, &at, "/api/openapi.json")
                .await
                .is_ok_and(|v| {
                    v.pointer("/info/title").and_then(|t| t.as_str()) == Some(homebox::TITLE)
                });
        if titled {
            Some(FoundLocal {
                address: at.address(),
            })
        } else {
            self.proxy.close_loopback(port);
            None
        }
    }

    pub async fn learn(&self, at: &Endpoint) -> (Option<String>, Vec<String>) {
        let hb = self.homebox(at);
        let domain = hb.primary_domain().await.ok().flatten();
        let accounts = hb
            .integrations()
            .await
            .map(|all| {
                all.into_iter()
                    .filter(|i| i.provider == "github")
                    .filter_map(|i| i.account_login)
                    .collect()
            })
            .unwrap_or_default();
        (domain, accounts)
    }

    pub async fn homebox_projects(&self, conn: &HomeboxConnection) -> Result<Vec<Project>, String> {
        let at = self.endpoint(conn)?;
        self.homebox(&at).projects().await.map_err(|e| e.why)
    }

    pub fn link_to(
        conn: &HomeboxConnection,
        projects: &[Project],
        wanted: &str,
        environment: Option<&str>,
    ) -> Result<HomeboxLink, String> {
        let p = match homebox::find(projects, wanted) {
            homebox::Found::One(p) => p,
            homebox::Found::Choose(choices) if choices.is_empty() => {
                return Err("Homebox has no projects yet".into());
            }
            homebox::Found::Choose(choices) => {
                return Err(format!(
                    "\"{wanted}\" is not one Homebox project. Choose one of: {}",
                    choices.join("; ")
                ));
            }
        };
        if !p.managed {
            return Err(format!(
                "Homebox does not manage {} yet, so it cannot deploy it: add it in Homebox first",
                p.repo_full_name
            ));
        }
        let environment = environment.unwrap_or(DEFAULT_ENVIRONMENT).to_owned();
        if !p.environments.is_empty() && !p.environments.iter().any(|e| e.name == environment) {
            let names: Vec<&str> = p.environments.iter().map(|e| e.name.as_str()).collect();
            return Err(format!(
                "{} has no environment {environment}; it has: {}",
                p.name,
                names.join(", ")
            ));
        }
        Ok(HomeboxLink {
            instance: Endpoint::parse(&conn.address)
                .map(|e| e.address())
                .unwrap_or_else(|_| conn.address.clone()),
            repo_full_name: p.repo_full_name,
            project_id: p.id,
            project_name: p.name,
            environment,
        })
    }

    pub async fn enable_remote_repo(
        &self,
        settings: &DaemonSettings,
        project: &ProjectAt,
        record: &dyn Record,
    ) -> Result<String, String> {
        let github = local_gh(settings)?;
        let (full, created) = match &project.repository {
            Some(full) => (full.clone(), false),
            None => match &project.homebox {
                Some(link) => {
                    record
                        .record(SettingChange::Repository(link.repo_full_name.clone()))
                        .await?;
                    (link.repo_full_name.clone(), false)
                }
                None => {
                    let full = format!("{}/{}", github.account, project.repo_name);
                    self.gh.create_private(&full).await?;
                    record
                        .record(SettingChange::Repository(full.clone()))
                        .await?;
                    (full, true)
                }
            },
        };
        let branch = active_branch(&project.code_dir).await;
        if !created {
            let _ = self.gh.pull(&project.code_dir, &full, &branch).await;
        }
        if has_branch(&project.code_dir, &branch).await {
            self.gh.push(&project.code_dir, &full, &branch).await?;
        }
        Ok(full)
    }

    pub async fn pull_remote(
        &self,
        settings: &DaemonSettings,
        code_dir: &Path,
        full_name: &str,
    ) -> Result<(), String> {
        local_gh(settings)?;
        let branch = active_branch(code_dir).await;
        self.gh.pull(code_dir, full_name, &branch).await
    }

    pub async fn push_remote(
        &self,
        settings: &DaemonSettings,
        code_dir: &Path,
        full_name: &str,
    ) -> Result<(), String> {
        local_gh(settings)?;
        let branch = active_branch(code_dir).await;
        if !has_branch(code_dir, &branch).await {
            return Ok(());
        }
        self.gh.push(code_dir, full_name, &branch).await
    }

    pub async fn upsert_homebox(
        &self,
        settings: &DaemonSettings,
        project: &ProjectAt,
        environment: Option<&str>,
        record: &dyn Record,
    ) -> Result<(HomeboxLink, Project), String> {
        let conn = settings.homebox.as_ref().ok_or(NO_HOMEBOX)?;
        local_gh(settings)?;
        let full = project.repository.as_deref().ok_or(NO_REMOTE_REPO)?;
        let at = self.endpoint(conn)?;
        let hb = self.homebox(&at);
        let branch = active_branch(&project.code_dir).await;
        if has_branch(&project.code_dir, &branch).await {
            self.gh.push(&project.code_dir, full, &branch).await?;
        }
        let env = environment
            .or_else(|| project.homebox.as_ref().map(|l| l.environment.as_str()))
            .unwrap_or(DEFAULT_ENVIRONMENT);
        let (p, _queued) = add_repository(&hb, full, env).await?;
        let fresh = hb.project(&p.id).await.unwrap_or(p);
        let link = HomeboxLink {
            instance: at.address(),
            repo_full_name: fresh.repo_full_name.clone(),
            project_id: fresh.id.clone(),
            project_name: fresh.name.clone(),
            environment: env.to_owned(),
        };
        record
            .record(SettingChange::Homebox(Some(link.clone())))
            .await?;
        Ok((link, fresh))
    }

    async fn publish(
        &self,
        settings: &DaemonSettings,
        project: &ProjectAt,
        record: &dyn Record,
    ) -> Result<String, String> {
        self.enable_remote_repo(settings, project, record).await
    }

    pub async fn deploy(
        &self,
        settings: &DaemonSettings,
        project: &ProjectAt,
        environment: Option<&str>,
        record: &dyn Record,
    ) -> Result<Deployed, String> {
        let conn = settings.homebox.as_ref().ok_or(NO_HOMEBOX)?;
        local_gh(settings)?;
        let _deploying = self.deploying(&project.code_dir)?;
        let at = self.endpoint(conn)?;
        let hb = self.homebox(&at);
        let commit = head(&project.code_dir).await?;
        let (link, watch) = match &project.homebox {
            Some(link) => {
                if Endpoint::parse(&link.instance).map(|e| e.address()).ok() != Some(at.address()) {
                    return Err(format!(
                        "the project is linked to the Homebox at {}, but the one connected is at \
                         {}: link it again",
                        link.instance,
                        at.address()
                    ));
                }
                let mut link = link.clone();
                if let Some(env) = environment {
                    link.environment = env.to_owned();
                }
                self.gh
                    .push(&project.code_dir, &link.repo_full_name, "main")
                    .await?;
                (link, Watch::Rule)
            }
            None => {
                let full = self.publish(settings, project, record).await?;
                let env = environment.unwrap_or(DEFAULT_ENVIRONMENT);
                let (p, queued) = add_repository(&hb, &full, env).await?;
                let link = HomeboxLink {
                    instance: at.address(),
                    repo_full_name: full,
                    project_id: p.id,
                    project_name: p.name,
                    environment: env.to_owned(),
                };
                record
                    .record(SettingChange::Homebox(Some(link.clone())))
                    .await?;
                (link, queued.map_or(Watch::Rule, Watch::Queued))
            }
        };
        homebox::deploy::deploy(&hb, &link, &commit, watch, &self.timing).await
    }

    pub async fn cleanup_homebox(
        &self,
        settings: &DaemonSettings,
        link: &HomeboxLink,
    ) -> Result<(), String> {
        let conn = settings.homebox.as_ref().ok_or(NO_HOMEBOX)?;
        let at = self.endpoint(conn)?;
        if Endpoint::parse(&link.instance).map(|e| e.address()).ok() != Some(at.address()) {
            return Err(format!(
                "the project is linked to the Homebox at {}, but the one connected is at {}",
                link.instance,
                at.address()
            ));
        }
        self.homebox(&at)
            .release(&link.project_id)
            .await
            .map_err(|e| e.why)
    }

    pub async fn delete_github_repo(
        &self,
        settings: &DaemonSettings,
        full_name: &str,
    ) -> Result<(), String> {
        local_gh(settings)?;
        self.gh.delete_repo(full_name).await
    }
}

impl Integrations {
    fn deploying(&self, dir: &Path) -> Result<Deploying<'_>, String> {
        if !self
            .deploying
            .lock()
            .expect("deploying lock")
            .insert(dir.to_owned())
        {
            return Err("a deploy of this project is already under way".into());
        }
        Ok(Deploying {
            of: &self.deploying,
            dir: dir.to_owned(),
        })
    }
}

fn local_gh(settings: &DaemonSettings) -> Result<&GitHubConnection, String> {
    let github = settings.github.as_ref().ok_or(NO_GITHUB)?;
    match github.way {
        GitHubWay::LocalGh => Ok(github),
        GitHubWay::DeviceFlow { .. } => Err(OAUTH_NO_PUSH.into()),
    }
}

async fn add_repository(
    hb: &Homebox<'_>,
    full: &str,
    environment: &str,
) -> Result<(Project, Option<String>), String> {
    let owner = full.split('/').next().unwrap_or_default();
    let integrations = hb.integrations().await.map_err(|e| e.why)?;
    let integration = integrations
        .iter()
        .find(|i| i.covers(owner))
        .ok_or_else(|| {
            format!(
                "Homebox has no GitHub integration that covers {owner}: connect that account in \
             Homebox's Integrations, then deploy again"
            )
        })?;
    hb.sync(&integration.id).await.map_err(|e| e.why)?;
    let projects = hb.projects().await.map_err(|e| e.why)?;
    let found = projects
        .into_iter()
        .find(|p| p.repo_full_name.eq_ignore_ascii_case(full))
        .ok_or_else(|| format!("Homebox does not see {full}, even after looking again"))?;
    if found.managed {
        return Ok((found, None));
    }
    let added = hb.add(&found.id).await.map_err(|e| e.why)?;
    let queued = added
        .deployments
        .iter()
        .find(|d| d.environment.eq_ignore_ascii_case(environment))
        .map(|d| d.id.clone());
    if queued.is_none()
        && let Some(note) = added.note
    {
        return Err(format!(
            "Homebox added {full} but did not deploy it: {note}"
        ));
    }
    Ok((found, queued))
}

async fn active_branch(code_dir: &Path) -> String {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(code_dir)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await;
    match out {
        Ok(out) if out.status.success() => {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if name.is_empty() || name == "HEAD" {
                "main".to_owned()
            } else {
                name
            }
        }
        _ => "main".to_owned(),
    }
}

async fn has_branch(code_dir: &Path, branch: &str) -> bool {
    let ref_spec = format!("refs/heads/{branch}^{{commit}}");
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(code_dir)
        .args(["rev-parse", "--verify", &ref_spec])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await;
    matches!(out, Ok(out) if out.status.success())
}

async fn head(code_dir: &Path) -> Result<String, String> {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(code_dir)
        .args(["rev-parse", "--verify", "refs/heads/main^{commit}"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("git could not be run: {e}"))?;
    if !out.status.success() {
        return Err("the project has no main branch to deploy".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
