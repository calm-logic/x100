use std::path::PathBuf;

use serde_json::json;
use x100_core::codebase::Codebase;
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::id::{CodebaseId, EnvironmentId, EvidenceId, FileId, TaskId};
use x100_core::party::{Actor, Party};

use super::{At, Plan, Refusal};
use crate::ids::new_id;

fn one(at: &At, event: ProjectEvent) -> Plan {
    Plan {
        events: vec![(Actor::Agent(at.id()), event)],
        ..Plan::default()
    }
}

pub(super) fn list_codebases(at: &At) -> Result<Plan, Refusal> {
    let codebases: Vec<_> = at
        .state
        .codebases()
        .map(|cb| {
            let branches: Vec<_> = at
                .state
                .branches()
                .filter(|b| b.codebase == cb.id)
                .map(|b| {
                    json!({
                        "id": b.id,
                        "task": b.task,
                        "worker": b.worker,
                        "name": b.name,
                        "status": b.status,
                    })
                })
                .collect();
            json!({
                "id": cb.id,
                "name": cb.name,
                "path": cb.path,
                "default_branch": cb.default_branch,
                "repository": cb.repository,
                "branches": branches,
            })
        })
        .collect();
    Ok(Plan {
        reply: Some(json!({ "codebases": codebases }).to_string()),
        ..Plan::default()
    })
}

pub(super) fn add_codebase(
    at: &At,
    name: &str,
    path: &str,
    default_branch: Option<&str>,
    repository: Option<&str>,
) -> Result<Plan, Refusal> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a codebase needs a name".into());
    }
    let path = path.trim();
    if path.is_empty() {
        return Err("a codebase needs a path".into());
    }
    let path_buf = PathBuf::from(path);
    if at.state.codebases().any(|c| c.path == path_buf) {
        return Err(format!("codebase at {path} is already attached"));
    }
    let codebase = Codebase {
        id: new_id(at.ctx.clock, CodebaseId::new),
        name: name.to_owned(),
        path: path_buf,
        default_branch: default_branch
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("main")
            .to_owned(),
        repository: repository
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    };
    Ok(one(at, ProjectEvent::CodebaseAdded(codebase)))
}

pub(super) fn list_environments(at: &At) -> Result<Plan, Refusal> {
    let envs: Vec<_> = at
        .state
        .environments()
        .map(|env| {
            json!({
                "id": env.id,
                "name": env.name,
                "kind": env.kind,
                "purpose": env.purpose,
                "url": env.url,
                "status": env.status,
            })
        })
        .collect();
    Ok(Plan {
        reply: Some(json!({ "environments": envs }).to_string()),
        ..Plan::default()
    })
}

pub(super) fn upsert_environment(
    at: &At,
    id: Option<EnvironmentId>,
    name: &str,
    kind: &EnvironmentKind,
    purpose: EnvironmentPurpose,
    url: Option<&str>,
    status: &EnvironmentStatus,
) -> Result<Plan, Refusal> {
    let name = name.trim();
    if name.is_empty() {
        return Err("an environment needs a name".into());
    }
    let (env_id, existed) = match id {
        Some(existing) => (existing, at.state.environment(existing).is_some()),
        None => (new_id(at.ctx.clock, EnvironmentId::new), false),
    };
    let known = at.state.environment(env_id);
    if matches!(kind, EnvironmentKind::Machine { .. })
        || known.is_some_and(|env| env.machine().is_some())
    {
        return Err("only the builder lets a project use another machine".into());
    }
    if known.is_some_and(|env| env.http.is_some()) {
        return Err("only the builder can change an environment with an HTTP capability".into());
    }
    let env = Environment {
        id: env_id,
        name: name.to_owned(),
        kind: kind.clone(),
        purpose,
        url: url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        status: status.clone(),
        http: None,
    };
    let event = if existed {
        ProjectEvent::EnvironmentUpdated(env)
    } else {
        ProjectEvent::EnvironmentAdded(env)
    };
    Ok(one(at, event))
}

pub(super) fn add_evidence(
    at: &At,
    task: TaskId,
    captured_on: Option<EnvironmentId>,
    kind: &EvidenceKind,
    file: Option<FileId>,
    summary: &str,
) -> Result<Plan, Refusal> {
    if at.state.task(task).is_none() {
        return Err(format!("there is no task {task}"));
    }
    let summary = summary.trim();
    if summary.is_empty() {
        return Err("evidence needs a summary".into());
    }
    if let Some(f) = file {
        at.files_exist(&[f])?;
    }
    let env_id = match captured_on {
        Some(eid) => {
            if eid != EnvironmentId::local() && at.state.environment(eid).is_none() {
                return Err(format!("there is no environment {eid}"));
            }
            eid
        }
        None => EnvironmentId::local(),
    };
    let item = EvidenceItem {
        id: new_id(at.ctx.clock, EvidenceId::new),
        task,
        comment: None,
        captured_on: env_id,
        by: Party::Agent(at.id()),
        kind: kind.clone(),
        file,
        summary: summary.to_owned(),
    };
    Ok(one(at, ProjectEvent::EvidenceRecorded(item)))
}
