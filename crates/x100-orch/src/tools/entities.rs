//! First-class entity tools: specification documents and specifications (chief writes, all read),
//! codebases, local/Homebox environments, and first-class evidence items.

use std::path::PathBuf;

use serde_json::json;
use x100_core::codebase::Codebase;
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::id::{CodebaseId, EnvironmentId, EvidenceId, FileId, SpecDocId, SpecId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::spec::{SpecDocument, SpecStatus, Specification};

use super::{At, Plan, Refusal};
use crate::ids::new_id;

fn one(at: &At, event: ProjectEvent) -> Plan {
    Plan {
        events: vec![(Actor::Agent(at.id()), event)],
        ..Plan::default()
    }
}

pub(super) fn list_spec_docs(at: &At) -> Result<Plan, Refusal> {
    let docs: Vec<_> = at
        .state
        .spec_docs()
        .map(|rec| {
            let count = at.state.specs_in_doc(rec.doc.id).len();
            json!({
                "id": rec.doc.id,
                "title": rec.doc.title,
                "description": rec.doc.description,
                "status": rec.doc.status,
                "revision": rec.doc.revision,
                "spec_count": count,
            })
        })
        .collect();
    Ok(Plan {
        reply: Some(json!({ "spec_docs": docs }).to_string()),
        ..Plan::default()
    })
}

pub(super) fn read_spec_doc(at: &At, doc: SpecDocId) -> Result<Plan, Refusal> {
    let rec = at
        .state
        .spec_doc(doc)
        .ok_or_else(|| format!("there is no specification document {doc}"))?;
    let specs: Vec<_> = at
        .state
        .specs_in_doc(doc)
        .into_iter()
        .map(|s| {
            json!({
                "id": s.spec.id,
                "code": s.spec.code,
                "title": s.spec.title,
                "body": s.spec.body,
                "category": s.spec.category,
                "subcategory": s.spec.subcategory,
                "order": s.spec.order,
                "status": s.spec.status,
                "revision": s.spec.revision,
            })
        })
        .collect();
    let reply = json!({
        "doc": {
            "id": rec.doc.id,
            "title": rec.doc.title,
            "description": rec.doc.description,
            "status": rec.doc.status,
            "revision": rec.doc.revision,
        },
        "diagram": at.state.spec_diagram(doc).map(|d| json!({
            "current": d.current.as_ref().map(|x| json!({"source": x.source, "preview": x.preview})),
            "history": d.history.iter().map(|h| json!({
                "source": h.diagram.source,
                "preview": h.diagram.preview,
                "removed": h.removed,
                "by": h.by,
                "at": h.at,
            })).collect::<Vec<_>>(),
        })),
        "specs": specs,
    });
    Ok(Plan {
        reply: Some(reply.to_string()),
        ..Plan::default()
    })
}

pub(super) fn write_spec_doc(
    at: &At,
    id: Option<SpecDocId>,
    title: &str,
    description: &str,
    status: SpecStatus,
) -> Result<Plan, Refusal> {
    let title = title.trim();
    if title.is_empty() {
        return Err("a specification document needs a title".into());
    }
    let (id, revision) = match id {
        Some(existing_id) => {
            let existing = at
                .state
                .spec_doc(existing_id)
                .ok_or_else(|| format!("there is no specification document {existing_id}"))?;
            (existing_id, existing.doc.revision + 1)
        }
        None => (new_id(at.ctx.clock, SpecDocId::new), 1),
    };
    let doc = SpecDocument {
        id,
        title: title.to_owned(),
        description: description.trim().to_owned(),
        status,
        author: at.id(),
        revision,
    };
    Ok(one(at, ProjectEvent::SpecDocumentWritten(doc)))
}

pub(super) fn delete_spec_doc(at: &At, doc: SpecDocId) -> Result<Plan, Refusal> {
    if at.state.spec_doc(doc).is_none() {
        return Err(format!("there is no specification document {doc}"));
    }
    Ok(one(at, ProjectEvent::SpecDocumentRemoved { doc }))
}

pub(super) fn change_spec_diagram(
    at: &At,
    doc: SpecDocId,
    source: Option<FileId>,
    preview: Option<FileId>,
) -> Result<Plan, Refusal> {
    if at.state.spec_doc(doc).is_none() {
        return Err(format!("there is no specification document {doc}"));
    }
    match (source, preview) {
        (None, None) => {}
        (Some(source), Some(preview)) if source != preview => {
            for file in [source, preview] {
                if at.state.file(file).is_none() {
                    return Err(format!("there is no durable file {file}"));
                }
            }
        }
        _ => return Err("a diagram needs distinct source and preview file ids".into()),
    }
    Ok(one(
        at,
        ProjectEvent::SpecDiagramChanged {
            doc,
            source,
            preview,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn upsert_spec(
    at: &At,
    id: Option<SpecId>,
    doc: SpecDocId,
    code: Option<&str>,
    title: &str,
    body: &str,
    category: &str,
    subcategory: Option<&str>,
    order: Option<u32>,
    status: SpecStatus,
) -> Result<Plan, Refusal> {
    if at.state.spec_doc(doc).is_none() {
        return Err(format!("there is no specification document {doc}"));
    }
    let title = title.trim();
    if title.is_empty() {
        return Err("a specification needs a title".into());
    }
    let category = category.trim();
    if category.is_empty() {
        return Err("a specification needs a category".into());
    }
    let subcategory = subcategory
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let code = code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let (spec_id, revision, default_order) = match id {
        Some(existing_id) => {
            let existing = at
                .state
                .spec_entity(existing_id)
                .ok_or_else(|| format!("there is no specification {existing_id}"))?;
            (existing_id, existing.spec.revision + 1, existing.spec.order)
        }
        None => (
            new_id(at.ctx.clock, SpecId::new),
            1,
            at.state.specs_in_doc(doc).len() as u32,
        ),
    };
    let spec = Specification {
        id: spec_id,
        doc,
        code,
        title: title.to_owned(),
        body: body.to_owned(),
        category: category.to_owned(),
        subcategory,
        order: order.unwrap_or(default_order),
        status,
        author: at.id(),
        revision,
    };
    Ok(one(at, ProjectEvent::SpecificationWritten(spec)))
}

pub(super) fn delete_spec(at: &At, spec: SpecId) -> Result<Plan, Refusal> {
    if at.state.spec_entity(spec).is_none() {
        return Err(format!("there is no specification {spec}"));
    }
    Ok(one(at, ProjectEvent::SpecificationRemoved { spec }))
}

pub(super) fn reorder_specs(at: &At, doc: SpecDocId, order: &[SpecId]) -> Result<Plan, Refusal> {
    if at.state.spec_doc(doc).is_none() {
        return Err(format!("there is no specification document {doc}"));
    }
    for sid in order {
        let Some(rec) = at.state.spec_entity(*sid) else {
            return Err(format!("there is no specification {sid}"));
        };
        if rec.spec.doc != doc {
            return Err(format!(
                "specification {sid} does not belong to document {doc}"
            ));
        }
    }
    Ok(one(
        at,
        ProjectEvent::SpecificationReordered {
            doc,
            order: order.to_vec(),
        },
    ))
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
