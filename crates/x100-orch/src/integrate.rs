//! A deploy, done by the daemon in the background once the gate let the call through or the
//! builder approved it. It takes minutes, so it holds neither the driver's call nor the project's
//! lock. What it makes true on the way (the repository, the link) is recorded at once; the action
//! ends when it is done, and the agent is told through its inbox: as the decision's result for a
//! held call, or as `Finished` for one that was let through.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use x100_core::action::{Action, Decision};
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::EnvironmentId;
use x100_core::inbox::InboxItem;
use x100_core::integration::HomeboxLink;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::settings::DaemonSettings;
use x100_integrations::homebox;
use x100_integrations::{Deployed, Integrations, ProjectAt, Record};

use crate::ctx::{Events, ProjectCtx};
use crate::gate;
use crate::settle::deliver;
use crate::store::blocking;
use crate::tools::{DeployJob, RemoteRepoJob, UpsertHomeboxJob};

/// A pending `update_project_settings(remote_repo: true)` executed outside the project's writer
/// lock so creating a private GitHub repository and pushing do not block other calls.
pub(crate) struct PendingRemoteRepo {
    pub action: Action,
    pub job: RemoteRepoJob,
    pub tell: bool,
}

/// A pending `upsert_homebox` executed outside the project's writer lock.
pub(crate) struct PendingUpsertHomebox {
    pub action: Action,
    pub job: UpsertHomeboxJob,
    pub tell: bool,
}

/// What the connected Homebox's projects were found to be, before a call that reads them.
pub(crate) type Prefetched = Option<Result<Vec<crate::tools::HomeboxProject>, String>>;

/// The connected Homebox's projects, for a call that reads them; `None` for any other call, or
/// with no Homebox connected.
pub(crate) async fn prefetch(
    integrations: Option<&Integrations>,
    call: &x100_core::tool::ToolCall,
    settings: &DaemonSettings,
) -> Prefetched {
    use x100_core::tool::ToolCall;
    if !matches!(
        call,
        ToolCall::ListIntegrations {} | ToolCall::LinkProject { .. }
    ) {
        return None;
    }
    let conn = settings.homebox.as_ref()?;
    Some(match integrations {
        Some(i) => i.homebox_projects(conn).await,
        None => Err("this daemon has no integrations".into()),
    })
}

/// What the driver reads at once.
pub(crate) fn started(action: &Action) -> String {
    serde_json::json!({
        "under_way": action.id,
        "message": "The deploy is under way. Its result, with the address or why it failed, \
                    reaches your inbox when it is done; you may end your turn meanwhile.",
    })
    .to_string()
}

/// Starts the deploy. `held` says the builder approved it, so the result is the decision's.
pub(crate) fn start(
    ctx: Arc<ProjectCtx>,
    integrations: Arc<Integrations>,
    settings: DaemonSettings,
    action: Action,
    job: DeployJob,
    held: bool,
) {
    tokio::spawn(async move {
        let result = run(&ctx, &integrations, &settings, &job).await;
        let (error, words, env_sync) = match result {
            Ok(done) => {
                let words = told(&done);
                (
                    None,
                    words,
                    Some((done.link, done.environments, done.address)),
                )
            }
            Err(why) => (
                Some(why.clone()),
                format!("The deploy failed: {why}. Tell the builder why."),
                None,
            ),
        };
        let item = if held {
            x100_gate::tell_agent(action.id, Decision::Approved, Some(words))
        } else {
            InboxItem::Finished {
                action: action.id,
                result: words,
            }
        };
        let id = action.id;
        let done = blocking(move || {
            let w = ctx.writer();
            let mut events = Events::new();
            if let Some((link, envs, address)) = env_sync {
                let synced =
                    w.read(|s| homebox_environment_events(s, &link, &envs, address.as_deref()));
                events.extend(synced.into_iter().map(|e| (Actor::Daemon, e)));
            }
            let tell = deliver(w.clock(), action.agent, item);
            events.push(gate::finished(id, error));
            events.push(tell);
            w.append(events).map(drop)
        })
        .await;
        if let Err(e) = done {
            eprintln!("x100: the end of action {id} is not in the log: {e}");
        }
    });
}

/// Completes a pending `update_project_settings(remote_repo: true)` outside the writer lock.
pub(crate) async fn finish_remote_repo(
    ctx: Arc<ProjectCtx>,
    integrations: Option<Arc<Integrations>>,
    settings: DaemonSettings,
    pending: Box<PendingRemoteRepo>,
) -> Result<String, String> {
    let PendingRemoteRepo { action, job, tell } = *pending;
    let res = async {
        let integrations =
            integrations.ok_or_else(|| "this daemon has no integrations".to_owned())?;
        let read = Arc::clone(&ctx);
        let project = blocking(move || project_at(&read))
            .await
            .ok_or_else(|| "the project has no code yet: set it up first".to_owned())?;
        let record = Recorder {
            ctx: Arc::clone(&ctx),
            by: Actor::Agent(action.agent),
        };
        integrations
            .enable_remote_repo(&settings, &project, &record)
            .await
    }
    .await;

    let id = action.id;
    let agent = action.agent;
    match res {
        Ok(full) => {
            let mut extra = job.extra_events;
            let reply = json!({
                "remote_repo": true,
                "repository": full,
                "auto_sync": true,
            })
            .to_string();
            let reply_for_tell = reply.clone();
            let appended = blocking(move || {
                let w = ctx.writer();
                extra.push((
                    Actor::Agent(agent),
                    ProjectEvent::SettingChanged(SettingChange::RemoteRepo(true)),
                ));
                extra.push(gate::finished(id, None));
                if tell {
                    extra.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(id, Decision::Approved, Some(reply_for_tell)),
                    ));
                }
                w.append(extra)
                    .map(drop)
                    .map_err(|e| format!("the log refused it: {e}"))
            })
            .await;
            appended?;
            Ok(reply)
        }
        Err(why) => {
            let err_copy = why.clone();
            let _ = blocking(move || {
                let w = ctx.writer();
                let mut events = vec![gate::finished(id, Some(err_copy.clone()))];
                if tell {
                    events.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(
                            id,
                            Decision::Approved,
                            Some(format!("It could not be carried out: {err_copy}")),
                        ),
                    ));
                }
                w.append(events)
            })
            .await;
            Err(why)
        }
    }
}

/// Completes a pending `upsert_homebox` outside the writer lock, syncing all discovered Homebox
/// environments and URLs into first-class `Environment` records.
pub(crate) async fn finish_upsert_homebox(
    ctx: Arc<ProjectCtx>,
    integrations: Option<Arc<Integrations>>,
    settings: DaemonSettings,
    pending: Box<PendingUpsertHomebox>,
) -> Result<String, String> {
    let PendingUpsertHomebox { action, job, tell } = *pending;
    let res = async {
        let integrations =
            integrations.ok_or_else(|| "this daemon has no integrations".to_owned())?;
        let read = Arc::clone(&ctx);
        let project = blocking(move || project_at(&read))
            .await
            .ok_or_else(|| "the project has no code yet: set it up first".to_owned())?;
        let record = Recorder {
            ctx: Arc::clone(&ctx),
            by: Actor::Agent(action.agent),
        };
        integrations
            .upsert_homebox(&settings, &project, job.environment.as_deref(), &record)
            .await
    }
    .await;

    let id = action.id;
    let agent = action.agent;
    match res {
        Ok((link, hb_project)) => {
            let env_summaries: Vec<_> = hb_project
                .environments
                .iter()
                .map(|e| homebox_env_json(&link, e))
                .collect();
            let reply = json!({
                "homebox_project": link.project_name,
                "project_id": link.project_id,
                "repository": link.repo_full_name,
                "environment": link.environment,
                "homebox": link.instance,
                "environments": env_summaries,
            })
            .to_string();
            let reply_for_tell = reply.clone();
            let envs = hb_project.environments;
            let appended = blocking(move || {
                let w = ctx.writer();
                let mut events = Events::new();
                let synced = w.read(|s| homebox_environment_events(s, &link, &envs, None));
                events.extend(synced.into_iter().map(|e| (Actor::Agent(agent), e)));
                events.push(gate::finished(id, None));
                if tell {
                    events.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(id, Decision::Approved, Some(reply_for_tell)),
                    ));
                }
                w.append(events)
                    .map(drop)
                    .map_err(|e| format!("the log refused it: {e}"))
            })
            .await;
            appended?;
            Ok(reply)
        }
        Err(why) => {
            let err_copy = why.clone();
            let _ = blocking(move || {
                let w = ctx.writer();
                let mut events = vec![gate::finished(id, Some(err_copy.clone()))];
                if tell {
                    events.push(deliver(
                        w.clock(),
                        agent,
                        x100_gate::tell_agent(
                            id,
                            Decision::Approved,
                            Some(format!("It could not be carried out: {err_copy}")),
                        ),
                    ));
                }
                w.append(events)
            })
            .await;
            Err(why)
        }
    }
}

/// Best-effort fast-forward pull of `main` from the project's remote GitHub repository when
/// `settings.remote_repo` is enabled. Logs warnings and never blocks or overwrites local work.
pub(crate) async fn maybe_auto_pull(
    ctx: &Arc<ProjectCtx>,
    integrations: Option<&Integrations>,
    settings: &DaemonSettings,
) {
    let Some(integrations) = integrations else {
        return;
    };
    if Integrations::can_enable_remote_repo(settings).is_err() {
        return;
    }
    let read = Arc::clone(ctx);
    let target = blocking(move || {
        read.store.log.with_state(|s| {
            let p = s.project()?;
            if !p.settings.remote_repo {
                return None;
            }
            Some((p.code_dir.clone()?, p.repository.clone()?))
        })
    })
    .await;
    let Some((dir, repo)) = target else {
        return;
    };
    if let Err(e) = integrations.pull_remote(settings, &dir, &repo).await {
        eprintln!("x100: auto-pull from {repo} skipped: {e}");
    }
}

/// Spawns a background push of `main` to the project's remote GitHub repository when
/// `settings.remote_repo` is enabled.
pub(crate) fn spawn_auto_push(
    ctx: Arc<ProjectCtx>,
    integrations: Option<Arc<Integrations>>,
    settings: DaemonSettings,
) {
    let Some(integrations) = integrations else {
        return;
    };
    if Integrations::can_enable_remote_repo(&settings).is_err() {
        return;
    }
    tokio::spawn(async move {
        let read = Arc::clone(&ctx);
        let target = blocking(move || {
            read.store.log.with_state(|s| {
                let p = s.project()?;
                if !p.settings.remote_repo {
                    return None;
                }
                Some((p.code_dir.clone()?, p.repository.clone()?))
            })
        })
        .await;
        let Some((dir, repo)) = target else {
            return;
        };
        if let Err(e) = integrations.push_remote(&settings, &dir, &repo).await {
            eprintln!("x100: auto-push to {repo} failed: {e}");
        }
    });
}

/// Maps Homebox's reported environments and instance URLs to `EnvironmentAdded` /
/// `EnvironmentUpdated` events against the project's current state.
pub(crate) fn homebox_environment_events(
    state: &ProjectState,
    link: &HomeboxLink,
    envs: &[homebox::Environment],
    fallback_address: Option<&str>,
) -> Vec<ProjectEvent> {
    let mut events = Vec::new();
    for env in envs {
        let id = EnvironmentId::homebox(&link.project_id, &env.name);
        let purpose = match env.name.to_ascii_lowercase().as_str() {
            "prod" | "production" => EnvironmentPurpose::Production,
            "staging" | "stage" => EnvironmentPurpose::Staging,
            "preview" => EnvironmentPurpose::Preview,
            _ => EnvironmentPurpose::Development,
        };
        let mut url = env.instances.iter().find_map(|i| i.url.clone());
        if url.is_none()
            && env.name.eq_ignore_ascii_case(&link.environment)
            && let Some(addr) = fallback_address
        {
            url = Some(addr.to_owned());
        }
        let status = homebox_env_status(env);
        let desired = Environment {
            id,
            name: format!("Homebox ({})", env.name),
            kind: EnvironmentKind::Homebox {
                instance: link.instance.clone(),
                project_id: link.project_id.clone(),
                project_name: link.project_name.clone(),
                environment: env.name.clone(),
            },
            purpose,
            url,
            status,
            http: state.environment(id).and_then(|env| env.http.clone()),
        };
        // Always emit `EnvironmentUpdated` (an upsert in the fold) so syncing in the same event
        // batch as `SettingChange::Homebox` never collides with `sync_homebox_environment`.
        if state.environment(id) != Some(&desired) {
            events.push(ProjectEvent::EnvironmentUpdated(desired));
        }
    }
    events
}

fn homebox_env_status(env: &homebox::Environment) -> EnvironmentStatus {
    if let Some(bad) = env
        .instances
        .iter()
        .find(|i| i.url.is_some() && i.status == "unreachable")
    {
        return EnvironmentStatus::Failed {
            reason: format!(
                "{} is unreachable",
                bad.service_name.as_deref().unwrap_or("service")
            ),
        };
    }
    match env.deployment.as_ref().map(|d| d.status.as_str()) {
        Some("failed") => EnvironmentStatus::Failed {
            reason: "deployment failed".into(),
        },
        Some("queued" | "building") => EnvironmentStatus::Deploying,
        Some("staged") => EnvironmentStatus::Stopped,
        _ => EnvironmentStatus::Active,
    }
}

pub(crate) fn homebox_env_json(
    link: &HomeboxLink,
    env: &homebox::Environment,
) -> serde_json::Value {
    let urls: Vec<&str> = env
        .instances
        .iter()
        .filter_map(|i| i.url.as_deref())
        .collect();
    json!({
        "id": EnvironmentId::homebox(&link.project_id, &env.name),
        "name": env.name,
        "status": env.deployment.as_ref().map(|d| d.status.as_str()).unwrap_or("active"),
        "url": urls.first().copied(),
        "urls": urls,
    })
}

/// The project as it is now, as a deploy needs it.
pub(crate) fn project_at(ctx: &ProjectCtx) -> Option<ProjectAt> {
    ctx.store.log.with_state(|s| {
        let p = s.project()?;
        Some(ProjectAt::new(
            p.code_dir.as_deref()?,
            p.homebox.clone(),
            p.repository.clone(),
        ))
    })
}

async fn run(
    ctx: &Arc<ProjectCtx>,
    integrations: &Integrations,
    settings: &DaemonSettings,
    job: &DeployJob,
) -> Result<Deployed, String> {
    let read = Arc::clone(ctx);
    let project = blocking(move || project_at(&read))
        .await
        .ok_or("the project has no code to deploy")?;
    let record = Recorder {
        ctx: Arc::clone(ctx),
        by: Actor::Daemon,
    };
    integrations
        .deploy(settings, &project, job.environment.as_deref(), &record)
        .await
}

fn told(done: &Deployed) -> String {
    let short: String = done.commit.chars().take(12).collect();
    let env_lines: Vec<String> = done
        .environments
        .iter()
        .filter_map(|e| {
            let urls: Vec<&str> = e
                .instances
                .iter()
                .filter_map(|i| i.url.as_deref())
                .collect();
            (!urls.is_empty()).then(|| format!("{}: {}", e.name, urls.join(", ")))
        })
        .collect();
    let env_suffix = if env_lines.is_empty() {
        String::new()
    } else {
        format!("\nEnvironments: {}", env_lines.join(" | "))
    };
    match &done.address {
        // The address on a line of its own as well, where a model or a script reads it as a value.
        Some(address) => format!(
            "The deploy is live at {address} (commit {short}). Tell the builder the address.\n\
             Address: {address}{env_suffix}"
        ),
        None => format!(
            "The deploy is live (commit {short}), but Homebox gives it no public address: it \
             has no public service.{env_suffix}"
        ),
    }
}

/// Appends each setting a step makes true.
pub(crate) struct Recorder {
    pub ctx: Arc<ProjectCtx>,
    pub by: Actor,
}

#[async_trait]
impl Record for Recorder {
    async fn record(&self, change: SettingChange) -> Result<(), String> {
        let (ctx, by) = (Arc::clone(&self.ctx), self.by);
        blocking(move || {
            ctx.writer()
                .append(vec![(by, ProjectEvent::SettingChanged(change))])
                .map(drop)
                .map_err(|e| format!("the log refused it: {e}"))
        })
        .await
    }
}
