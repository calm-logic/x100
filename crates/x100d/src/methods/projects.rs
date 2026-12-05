mod creation;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::credential::Projects;
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::party::Actor;
use x100_core::project::{Opened, SettingChange};
use x100_orch::new_id;
use x100_proto::{
    ArchiveProject, ChangeProjectSetting, CreateProject, DeleteProject, Done, ErrorCode,
    GetProject, PreviewStarted, ProjectCreated, ProjectList, ProjectSummary, RenameProject,
    RpcError, StartPreview, StopPreview,
};
use x100_store::{Git, ProjectStore, project_dir};

use super::{blocking, project, refused, store_error};
use crate::defaults;
use crate::hub::Hub;

pub fn list(hub: &Hub) -> ProjectList {
    let entries: Vec<(ProjectId, bool)> = hub
        .log
        .with_state(|d| d.projects().map(|(id, p)| (id, p.archived)).collect());
    let projects = entries
        .into_iter()
        // A project whose creation was cut short has no open log.
        .filter_map(|(id, archived)| {
            let store = hub.project(id)?;
            Some(store.log.with_state(|p| {
                let project = p.project();
                ProjectSummary {
                    project: id,
                    name: project.map(|p| p.name()).map(str::to_owned),
                    dir: project
                        .and_then(|p| p.code_dir.as_ref())
                        .map(|d| d.display().to_string()),
                    live: p.is_live(),
                    agents: p.agent_count() as u32,
                    archived,
                }
            }))
        })
        .collect();
    ProjectList { projects }
}

pub fn get(hub: &Hub, p: GetProject) -> Result<ProjectState, RpcError> {
    Ok(project(hub, p.project)?.log.state())
}

/// A new project: its store in the daemon's data directory under its id, and its CEO. On an
/// existing folder, that folder is its code directory from the start.
pub async fn create(hub: &Hub, p: CreateProject) -> Result<ProjectCreated, RpcError> {
    let _creation = hub.creating_project.lock().await;
    if hub
        .log
        .with_state(|d| d.machines().all(|m| m.harnesses.is_empty()))
    {
        return Err(RpcError::new(
            ErrorCode::Unavailable,
            "no harness is available on this machine, so no agent could work",
        ));
    }
    let rejected = |m: String| RpcError::new(ErrorCode::Rejected, m);
    let scripted = hub.config.scripts_dir.is_some();
    let settings = p
        .settings
        .unwrap_or_else(|| hub.log.with_state(|d| defaults::settings(d, scripted)));
    let owns_directory = !matches!(p.source, x100_proto::ProjectSource::Local { .. });
    let (name, code_dir) = creation::prepare(hub, p.source).await.map_err(rejected)?;
    let clock = Arc::clone(&hub.clock);
    let id = new_id(&*clock, ProjectId::new);
    let clean = hub.vault.redactor();
    let directory = project_dir(&hub.config.data_dir, id);
    let daemon_log = hub.log.clone();
    let store = blocking(move || {
        let claim = std::fs::create_dir_all(directory.parent().expect("the project's store parent"))
            .and_then(|()| std::fs::create_dir(&directory));
        if let Err(error) = claim {
            if owns_directory {
                let _ = std::fs::remove_dir_all(&code_dir);
            }
            return Err(rejected(error.to_string()));
        }
        let persist = || {
            let (store, opened) = open_store(&directory, &code_dir, Arc::clone(&clock))
                .map_err(rejected)?;
            store.index_threads(move |s| clean.redact_str(s)).map_err(|e| rejected(e.to_string()))?;
            store.log.append_all(vec![
                (Actor::Builder, ProjectEvent::Created {
                    name,
                    ceo: new_id(&*clock, AgentId::new),
                    charter: "Own this project, from what the builder asks for to a result the builder accepts.".into(),
                    effort: defaults::ceo_effort(),
                    settings,
                }),
                (Actor::Builder, ProjectEvent::CodeDirSet { dir: code_dir.clone() }),
                (Actor::Builder, ProjectEvent::Opened(opened)),
            ]).map_err(|e| store_error(&e))?;
            daemon_log.append(Actor::Builder, DaemonEvent::ProjectAdded { project: id })
                .map_err(|e| store_error(&e))?;
            Ok(store)
        };
        let result: Result<_, RpcError> = persist();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(directory);
            if owns_directory {
                let _ = std::fs::remove_dir_all(code_dir);
            }
        }
        result
    }).await?;
    hub.open_project(id, store.clone());
    hub.start_project(id, store);
    Ok(ProjectCreated { project: id })
}

/// The folder a project starts on: absolute, there, and no other project's.
fn existing_folder(hub: &Hub, dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err("the folder must be an absolute path".into());
    }
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let taken = list(hub)
        .projects
        .iter()
        .any(|p| p.dir.as_deref() == Some(&*dir.to_string_lossy()));
    if taken {
        return Err(format!("{} is a project already", dir.display()));
    }
    Ok(dir)
}

fn open_store(
    dir: &Path,
    code: &Path,
    clock: Arc<dyn x100_core::time::Clock>,
) -> Result<(ProjectStore, Opened), String> {
    let cannot = |e: x100_store::Error| format!("{} cannot be a project: {e}", code.display());
    let git = Git::new(code);
    // Asked before `prepare`, so a refused folder is left as it was. A folder with no
    // repository yet gets one with a branch.
    if code.join(".git").exists()
        && let Err(e) = git.current_branch(code)
    {
        return Err(format!(
            "{} has no branch checked out, so x100 has nowhere to merge the builder's \
                     work: check out a branch and try again ({e})",
            code.display()
        ));
    }
    let (added, held) = git.prepare_holding().map_err(cannot)?;
    let opened = git.opened(added, held).map_err(cannot)?;
    let store = ProjectStore::open(dir, clock).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok((store, opened))
}

/// Whether the builder's setup for the project's sandboxes can be used on this machine: what
/// `SandboxSetup::check` says, and each path there, and none of the daemon's data or the
/// project's own folder, whose uncommitted work and other agents' worktrees no sandbox sees.
fn sandbox_setup_ok(
    setup: &x100_core::sandbox::SandboxSetup,
    data: &Path,
    code: Option<&Path>,
) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    setup.check(&home)?;
    // Where each path leads is compared with where the home leads, which differ when the home
    // is itself reached by a link.
    let real_home = home.canonicalize().unwrap_or_else(|_| home.clone());
    for p in &setup.show {
        if !p.exists() {
            return Err(format!("{} does not exist", p.display()));
        }
        let shown = p.canonicalize().unwrap_or_else(|_| p.clone());
        if let Some(found) = x100_core::sandbox::shows_credentials(&shown, &real_home) {
            return Err(format!(
                "{} leads to {}, where credentials are kept",
                p.display(),
                found.display()
            ));
        }
        for private in std::iter::once(data).chain(code) {
            let private = private
                .canonicalize()
                .unwrap_or_else(|_| private.to_owned());
            if shown.starts_with(&private) || private.starts_with(&shown) {
                return Err(format!(
                    "{} would show {}, which no sandbox may see",
                    p.display(),
                    private.display()
                ));
            }
        }
    }
    Ok(())
}

pub async fn rename(hub: &Hub, p: RenameProject) -> Result<Done, RpcError> {
    hub.orch.rename(p.project, p.name).await.map_err(refused)?;
    Ok(Done {})
}

pub async fn archive(hub: &Hub, p: ArchiveProject) -> Result<Done, RpcError> {
    let current = hub
        .log
        .with_state(|d| d.project(p.project).map(|entry| entry.archived))
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no project {}", p.project)))?;
    if current == p.archived {
        return Ok(Done {});
    }
    let log = hub.log.clone();
    let event = if p.archived {
        DaemonEvent::ProjectArchived { project: p.project }
    } else {
        DaemonEvent::ProjectUnarchived { project: p.project }
    };
    blocking(move || log.append(Actor::Builder, event))
        .await
        .map_err(|e| store_error(&e))?;
    Ok(Done {})
}

/// Permanently deletes a project and all local x100 data (event log, specs, files, agentic memory,
/// skills, worktrees, and project-scoped credentials). Remote Homebox infrastructure and the remote
/// GitHub repository are only cleaned up when explicitly selected by the builder.
pub async fn delete(hub: &Hub, p: DeleteProject) -> Result<Done, RpcError> {
    let store = project(hub, p.project)?;
    let (code_dir, homebox, repository) = store.log.with_state(|s| {
        let proj = s.project();
        (
            proj.and_then(|pr| pr.code_dir.clone()),
            proj.and_then(|pr| pr.homebox.clone()),
            proj.and_then(|pr| pr.repository.clone()),
        )
    });
    let daemon_settings = hub.log.with_state(|d| d.settings().clone());

    // Clean up remote infrastructure first if explicitly requested.
    if p.delete_remote_infra
        && let Some(link) = homebox.as_ref()
    {
        hub.integrations
            .cleanup_homebox(&daemon_settings, link)
            .await
            .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
    }

    // Delete remote GitHub repository second if explicitly requested.
    if p.delete_remote_repo
        && let Some(full_name) = repository
            .as_deref()
            .or_else(|| homebox.as_ref().map(|l| l.repo_full_name.as_str()))
    {
        hub.integrations
            .delete_github_repo(&daemon_settings, full_name)
            .await
            .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
    }

    // Stop runtime activity and release store handles before removing files from disk.
    hub.orch.detach_project(p.project).await;
    hub.remove_project(p.project);
    drop(store);

    let data_dir = project_dir(&hub.config.data_dir, p.project);
    let x100_dir = code_dir.map(|d| d.join(".x100"));
    blocking(move || {
        remove_if_exists(&data_dir)?;
        if let Some(dir) = x100_dir {
            remove_if_exists(&dir)?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|why| RpcError::new(ErrorCode::Internal, why))?;

    // Clean up credentials exclusively scoped to this project, or strip this project from shared
    // multi-project scopes.
    let creds: Vec<_> = hub
        .log
        .with_state(|d| d.credentials().map(|c| c.credential.clone()).collect());
    let (vault, log) = (hub.vault.clone(), hub.log.clone());
    let id = p.project;
    blocking(move || {
        for cred in creds {
            let Projects::Only(mut projects) = cred.scope.projects.clone() else {
                continue;
            };
            if !projects.remove(&id) {
                continue;
            }
            if projects.is_empty() {
                if let Err(e) = vault.remove(cred.reference) {
                    eprintln!(
                        "x100d: credential {} for deleted project {id} could not be removed: {e}",
                        cred.reference
                    );
                }
                let _ = log.append(
                    Actor::Builder,
                    DaemonEvent::CredentialRemoved {
                        credential: cred.reference,
                    },
                );
            } else {
                let mut scope = cred.scope.clone();
                scope.projects = Projects::Only(projects);
                let _ = vault.set_scope(cred.reference, scope.clone());
                let _ = log.append(
                    Actor::Builder,
                    DaemonEvent::CredentialScopeSet {
                        credential: cred.reference,
                        scope,
                    },
                );
            }
        }
        log.append(Actor::Builder, DaemonEvent::ProjectDeleted { project: id })
    })
    .await
    .map_err(|e| store_error(&e))?;

    Ok(Done {})
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not remove {}: {e}", path.display())),
    }
}

pub async fn revoke_access(hub: &Hub, p: x100_proto::RevokeAccess) -> Result<Done, RpcError> {
    hub.orch
        .revoke_access(p.project, p.path)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn set_objective(hub: &Hub, p: x100_proto::SetObjective) -> Result<Done, RpcError> {
    hub.orch
        .set_objective(p.project, p.objective)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn change_setting(hub: &Hub, p: ChangeProjectSetting) -> Result<Done, RpcError> {
    let store = project(hub, p.project)?;
    // A link is checked with Homebox, and a repository is recorded only by x100's own deploy.
    match &p.change {
        SettingChange::Homebox(_) => {
            return Err(RpcError::new(
                ErrorCode::Rejected,
                "link or unlink Homebox with projects.link_homebox or .unlink_homebox",
            ));
        }
        SettingChange::Repository(_) => {
            return Err(RpcError::new(
                ErrorCode::Rejected,
                "a project's repository is recorded by x100 when remote repository is enabled",
            ));
        }
        SettingChange::RemoteRepo(true) => {
            let daemon_settings = hub.log.with_state(|d| d.settings().clone());
            x100_integrations::Integrations::can_enable_remote_repo(&daemon_settings)
                .map_err(|why| RpcError::new(ErrorCode::WrongState, why))?;
            let (at, already_ready) = store
                .log
                .with_state(|s| {
                    let p = s.project()?;
                    let at = x100_integrations::ProjectAt::new(
                        p.code_dir.as_deref()?,
                        p.homebox.clone(),
                        p.repository.clone(),
                    );
                    Some((at, p.settings.remote_repo && p.repository.is_some()))
                })
                .ok_or_else(|| {
                    RpcError::new(ErrorCode::WrongState, "the project has no code yet")
                })?;
            if !already_ready {
                let record = super::integrations::BuilderRecord(store.clone());
                hub.integrations
                    .enable_remote_repo(&daemon_settings, &at, &record)
                    .await
                    .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
            }
        }
        SettingChange::Check(Some(check)) => {
            check
                .check()
                .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
        }
        SettingChange::AfterMerge(Some(after)) => {
            after
                .check()
                .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
        }
        SettingChange::Sandbox(setup) => {
            let code = store
                .log
                .with_state(|s| s.project().and_then(|p| p.code_dir.clone()));
            sandbox_setup_ok(setup, &hub.config.data_dir, code.as_deref())
                .map_err(|why| RpcError::new(ErrorCode::Rejected, why))?;
        }
        _ => {}
    }
    if let SettingChange::Allow {
        harness,
        allowed: true,
    } = &p.change
        && hub.log.with_state(|d| d.harness(*harness).is_none())
    {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "no such harness on this machine",
        ));
    }
    let change = p.change;
    blocking(move || {
        store
            .log
            .append(Actor::Builder, ProjectEvent::SettingChanged(change))
    })
    .await
    .map_err(|e| store_error(&e))?;
    Ok(Done {})
}

pub async fn run_after_merge(
    hub: &Hub,
    p: x100_proto::RunAfterMerge,
) -> Result<x100_proto::AfterMergeRunning, RpcError> {
    let commit = hub.orch.run_after_merge(p.project).await.map_err(refused)?;
    Ok(x100_proto::AfterMergeRunning { commit })
}

pub async fn start_preview(hub: &Hub, p: StartPreview) -> Result<PreviewStarted, RpcError> {
    let url = hub
        .orch
        .start_preview(p.project)
        .await
        .map_err(preview_error)?;
    Ok(PreviewStarted { url })
}

pub async fn stop_preview(hub: &Hub, p: StopPreview) -> Result<Done, RpcError> {
    hub.orch
        .stop_preview(p.project)
        .await
        .map_err(preview_error)?;
    Ok(Done {})
}

fn preview_error(e: x100_orch::PreviewError) -> RpcError {
    match e {
        x100_orch::PreviewError::NotFound(m) => RpcError::new(ErrorCode::NotFound, m),
        x100_orch::PreviewError::WrongState(m) => RpcError::new(ErrorCode::WrongState, m),
        x100_orch::PreviewError::Unavailable(m) => RpcError::new(ErrorCode::Unavailable, m),
        x100_orch::PreviewError::Store(s) => store_error(&s),
    }
}
