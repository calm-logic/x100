//! The chief's `form_team`, `set_effort` and `set_budget`, and the tools that write the project's
//! records: `write_spec`, `add_file` and `set_preview`.

use std::collections::BTreeSet;

use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::harness::ModelChoice;
use x100_core::id::{AgentId, FileId};
use x100_core::ledger::Budgets;
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::spec::{SpecKind, SpecRevision, SpecStatus};
use x100_core::team::{LeadSpec, TeamOp};

use super::{At, Plan, Refusal};
use crate::ids::new_id;

fn ceo_only(at: &At, what: &str) -> Result<(), Refusal> {
    if at.is_ceo() {
        Ok(())
    } else {
        Err(format!("only the chief {what}"))
    }
}

fn one(at: &At, event: ProjectEvent) -> Plan {
    Plan {
        events: vec![(Actor::Agent(at.id()), event)],
        ..Plan::default()
    }
}

pub(super) fn form(at: &At, leads: &[LeadSpec]) -> Result<Plan, Refusal> {
    if !at.project.is_initialized() {
        return Err(super::setup::uninitialized(at));
    }
    let team = &at.project.team;
    if team
        .members()
        .any(|(_, p)| matches!(p, Position::Lead { .. }))
    {
        return Err(
            "the team is formed already: every later change to it is proposed to the builder \
             with `propose_change` (team), with the telemetry that shows the need"
                .into(),
        );
    }
    if leads.is_empty() {
        return Err(
            "a team needs at least one lead, since the chief hands work only to leads. One is \
             enough for a small project: name it for the area of the work, such as Tech for a \
             web app or another technical project, Marketing, or Data for a data analysis"
                .into(),
        );
    }
    let mut roles = BTreeSet::new();
    for lead in leads {
        let role = lead.role.trim().to_lowercase();
        if role.is_empty() {
            return Err("every lead needs a role".into());
        }
        if !roles.insert(role) {
            return Err(format!("two leads are named {}", lead.role));
        }
    }
    let mut events = Vec::new();
    let mut shaped = team.clone();
    let mut outlines = Vec::new();
    for lead in leads {
        let id = new_id(at.ctx.clock, AgentId::new);
        let position = Position::Lead {
            effort: lead.effort,
            budget: lead.budget,
        };
        shaped = shaped
            .apply(&TeamOp::Join {
                agent: id,
                position: position.clone(),
            })
            .map_err(|e| e.to_string())?;
        let appearance = at.child_look(&outlines);
        outlines.push(appearance.outline);
        events.push((
            Actor::Agent(at.id()),
            ProjectEvent::AgentAdded(Agent {
                id,
                role: lead.role.clone(),
                charter: lead.charter.clone(),
                position,
                appearance,
                max_concurrency: 1,
            }),
        ));
    }
    Budgets::in_force(&at.project.settings, &shaped)
        .check_leads()
        .map_err(|e| e.to_string())?;
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

pub(super) fn set_effort(at: &At, agent: AgentId, range: EffortRange) -> Result<Plan, Refusal> {
    at.live_agent(agent)?;
    let event = ProjectEvent::Agent {
        agent,
        event: AgentEvent::EffortSet(range),
    };
    Ok(one(at, event))
}

pub(super) fn set_budget(at: &At, lead: AgentId, budget: Money) -> Result<Plan, Refusal> {
    at.live_agent(lead)?;
    let shaped = at
        .project
        .team
        .apply(&TeamOp::SetBudget {
            agent: lead,
            budget,
        })
        .map_err(|e| e.to_string())?;
    Budgets::in_force(&at.project.settings, &shaped)
        .check_leads()
        .map_err(|e| e.to_string())?;
    let event = ProjectEvent::Agent {
        agent: lead,
        event: AgentEvent::BudgetSet(budget),
    };
    Ok(one(at, event))
}

/// Checks a task's list of models: each entry a model an allowed harness offers at its effort,
/// the one it names if it names one, inside `range`, and none twice. Without the daemon's
/// harnesses nothing says what a harness offers, so only its being allowed is checked.
pub(super) fn validate_models(
    at: &At,
    models: &[ModelChoice],
    range: EffortRange,
) -> Result<Vec<ModelChoice>, Refusal> {
    let allowed = &at.project.settings.allowed;
    for (i, entry) in models.iter().enumerate() {
        if models[..i].contains(entry) {
            return Err(format!("`models` names {} twice", entry.model.0));
        }
        if !range.contains(entry.effort) {
            return Err(format!(
                "`models` asks for {} at {:?} effort, outside the range {:?} to {:?} of the agent \
                 it goes to",
                entry.model.0,
                entry.effort,
                range.min(),
                range.max()
            ));
        }
        if let Some(h) = entry.harness
            && !allowed.contains(&h)
        {
            return Err(format!("harness {h} is not allowed in this project"));
        }
        let Some(daemon) = at.ctx.daemon else {
            continue;
        };
        let offered = || {
            daemon
                .harnesses()
                .filter(|h| allowed.contains(&h.id))
                .filter(|h| entry.harness.is_none_or(|e| e == h.id))
        };
        let offers = offered().any(|h| {
            h.models
                .iter()
                .any(|m| m.model == entry.model && m.levels.iter().any(|(e, _)| *e == entry.effort))
        });
        if !offers {
            let choices: Vec<String> = daemon
                .harnesses()
                .filter(|h| allowed.contains(&h.id) && !h.models.is_empty())
                .map(|h| {
                    let models: Vec<String> = h
                        .models
                        .iter()
                        .map(|m| {
                            let levels: Vec<String> = m
                                .levels
                                .iter()
                                .map(|(e, _)| format!("{e:?}").to_lowercase())
                                .collect();
                            format!("{} ({})", m.model.0, levels.join(", "))
                        })
                        .collect();
                    format!("{} {}: {}", h.kind.name(), h.id, models.join("; "))
                })
                .collect();
            return Err(if choices.is_empty() {
                "no harnesses or models are allowed in this project".into()
            } else {
                format!(
                    "no allowed harness offers {} at {:?} effort{}. Allowed: {}",
                    entry.model.0,
                    entry.effort,
                    entry
                        .harness
                        .map(|h| format!(" on {h}"))
                        .unwrap_or_default(),
                    choices.join(" | ")
                )
            });
        }
    }
    Ok(models.to_vec())
}

/// Reads the latest revision of one of the project's living specs, with its parsed headings and
/// linkable line items so agents can update it cleanly or link tasks to specific items.
pub(super) fn read_spec(at: &At, kind: SpecKind) -> Result<Plan, Refusal> {
    let reply = match at.state.spec(kind) {
        None => serde_json::json!({
            "spec": kind,
            "written": false,
            "note": format!("The {} has not been written yet.", spec_label(kind)),
        }),
        Some(rec) => {
            let s = &rec.spec;
            let author = at
                .state
                .agent(s.author)
                .map_or_else(|| s.author.to_string(), |a| a.role.clone());
            let headings = s.headings();
            let items: Vec<serde_json::Value> = s
                .items()
                .into_iter()
                .map(|i| {
                    serde_json::json!({
                        "section": i.section,
                        "marker": i.marker,
                        "code": i.code,
                        "key": i.key(),
                        "text": i.text,
                        "line": i.line,
                    })
                })
                .collect();
            serde_json::json!({
                "spec": s.kind,
                "written": true,
                "revision": s.revision,
                "status": s.status,
                "author": author,
                "headings": headings,
                "items": items,
                "body": s.body,
            })
        }
    };
    Ok(Plan {
        reply: Some(reply.to_string()),
        ..Plan::default()
    })
}

fn spec_label(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "BRD",
        SpecKind::Prd => "PRD",
        SpecKind::Add => "ADD",
    }
}

/// Only the chief updates the project's living specs (BRD, PRD and ADD), keeping the entire
/// roadmap coherent; leads propose specs or spec updates per their function via `message` or
/// `report`.
pub(super) fn write_spec(
    at: &At,
    kind: SpecKind,
    status: SpecStatus,
    body: &str,
) -> Result<Plan, Refusal> {
    ceo_only(
        at,
        "updates the specs: propose new specs or spec updates to the chief with `message` or in \
         your `report`",
    )?;
    let revision = at.state.spec(kind).map_or(1, |s| s.spec.revision + 1);
    let spec = SpecRevision {
        kind,
        author: at.id(),
        revision,
        status,
        body: body.to_owned(),
    };
    if let Some(item) = x100_core::spec::untitled_items(&spec).first() {
        return Err(format!(
            "line {} `{}` has no title after its requirement code. Write the title in words after \
             the code, as in `- BRD-1: The builder controls its team.`, or leave the code out and \
             write the line as its own title.",
            item.line,
            item.text.trim()
        ));
    }
    Ok(one(at, ProjectEvent::SpecWritten(spec)))
}

pub(super) fn add_file(
    at: &At,
    name: &str,
    media_type: &str,
    size: u64,
    hash: &ContentHash,
) -> Result<Plan, Refusal> {
    if !at.ctx.file_stored {
        return Err(format!(
            "no file {} is in the project's file store: put the bytes there first",
            hash.0
        ));
    }
    if name.trim().is_empty() {
        return Err("a file needs a name".into());
    }
    let file = FileRef {
        id: new_id(at.ctx.clock, FileId::new),
        name: name.to_owned(),
        media_type: media_type.to_owned(),
        size,
        hash: hash.clone(),
        added_by: Party::Agent(at.id()),
        attached_to: None,
        evidence: None,
    };
    Ok(one(at, ProjectEvent::FileAdded(file)))
}

/// The largest text file `read_file` gives back: about 64,000 tokens, a share of any model's
/// window that leaves room for the work.
pub(crate) const READ_TEXT_MAX: u64 = 256 * 1024;
/// The largest image `read_file` gives back: the model providers' own limit on one image.
pub(crate) const READ_IMAGE_MAX: u64 = 5 * 1024 * 1024;
/// The images `read_file` gives back as images: those every model provider x100 drives accepts.
const READ_IMAGES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Whether `read_file` gives `file` back as an image.
pub(crate) fn read_as_image(file: &FileRef) -> bool {
    READ_IMAGES.contains(&file.media_type.as_str())
}

/// Why `read_file` will not read `file`, before its bytes are read: too large for its kind.
pub(crate) fn unreadable(file: &FileRef) -> Option<String> {
    let (max, what) = if read_as_image(file) {
        (READ_IMAGE_MAX, "an image")
    } else {
        (READ_TEXT_MAX, "a text file")
    };
    (file.size > max).then(|| {
        format!(
            "{} ({}) is {} bytes, and `read_file` reads {what} of at most {max} bytes",
            file.name, file.id, file.size
        )
    })
}

/// One of the project's files, for the agent to read: a text file as its text, an image as the
/// image, which the tools server adds after this reply (`mcp.rs`). Only the project's own files:
/// the record is looked up in this project's state and the bytes in its own store.
pub(super) fn read_file(at: &At, file: FileId) -> Result<Plan, Refusal> {
    let rec = at
        .state
        .file(file)
        .ok_or_else(|| format!("there is no file {file} in this project"))?;
    let f = &rec.file;
    if let Some(why) = unreadable(f) {
        return Err(why);
    }
    let bytes = match at.ctx.file_read {
        Some(Ok(bytes)) => bytes,
        Some(Err(e)) => return Err(format!("{} ({file}) could not be read: {e}", f.name)),
        None => return Err(format!("{} ({file}) was not read", f.name)),
    };
    let head = format!("{} ({file}), {}, {} bytes", f.name, f.media_type, f.size);
    let reply = if read_as_image(f) {
        format!("{head}. The image follows.")
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => format!("{head}:\n{text}"),
            _ => {
                return Err(format!(
                    "{} ({file}) is {}, neither text nor a PNG, JPEG, GIF or WebP image, so \
                     `read_file` cannot give it to you",
                    f.name, f.media_type
                ));
            }
        }
    };
    Ok(Plan {
        reply: Some(reply),
        ..Plan::default()
    })
}

pub(super) fn set_preview(at: &At, url: &str) -> Result<Plan, Refusal> {
    if url.trim().is_empty() {
        return Err("a preview needs an address".into());
    }
    Ok(one(
        at,
        ProjectEvent::PreviewSet {
            url: url.to_owned(),
        },
    ))
}

/// Manager workers inherit their parent's range unless given a range of their own.
pub(super) fn worker_effort(effort: Option<EffortRange>, manager: bool) -> Option<EffortRange> {
    effort.or((!manager).then_some(EffortRange::LEAF_DEFAULT))
}

/// Chief or any manager. Create a new worker (manager or non-manager) under the caller.
#[allow(clippy::too_many_arguments)]
pub(super) fn create_worker(
    at: &At,
    role: &str,
    charter: &str,
    manager: bool,
    effort: Option<EffortRange>,
    budget: Option<Money>,
    max_concurrency: Option<u32>,
) -> Result<Plan, Refusal> {
    if !at.project.is_initialized() {
        return Err(super::setup::uninitialized(at));
    }
    let role = role.trim();
    if role.is_empty() {
        return Err("a new worker needs a role".into());
    }
    if effort.is_some() && !at.is_ceo() {
        return Err("leave `effort` out. The chief sets a worker's range with `set_effort`".into());
    }
    if budget.is_some() && !manager {
        return Err("only a manager worker (`manager: true`) can have its own budget".into());
    }
    if budget.is_some() && !at.is_ceo() {
        return Err("only the chief assigns a separate spending budget".into());
    }
    let max_concurrency = max_concurrency.unwrap_or(1);
    if max_concurrency == 0 {
        return Err("`max_concurrency` must be at least 1".into());
    }
    let id = new_id(at.ctx.clock, AgentId::new);
    let position = Position::Worker {
        parent: at.id(),
        effort: worker_effort(effort, manager),
        manager,
        budget,
    };
    let shaped = at
        .project
        .team
        .apply(&TeamOp::Join {
            agent: id,
            position: position.clone(),
        })
        .map_err(|e| e.to_string())?;
    Budgets::in_force(&at.project.settings, &shaped)
        .check_leads()
        .map_err(|e| e.to_string())?;
    let appearance = at.child_look(&[]);
    let agent = Agent {
        id,
        role: role.to_owned(),
        charter: charter.to_owned(),
        position,
        appearance,
        max_concurrency,
    };
    Ok(one(at, ProjectEvent::AgentAdded(agent)))
}

/// Lists placeholder secret references accessible to this project (never raw secret values).
pub(super) fn list_secrets(at: &At) -> Result<Plan, Refusal> {
    let mut secrets: Vec<serde_json::Value> = Vec::new();
    if let Some(daemon) = at.ctx.daemon {
        for rec in daemon.credentials() {
            let cred = &rec.credential;
            let allowed = match at.ctx.project_id {
                Some(pid) => cred.visible_to(pid),
                None => matches!(
                    cred.vault_scope(),
                    x100_core::credential::VaultScope::Global
                ),
            };
            if !allowed {
                continue;
            }
            let scope = match cred.vault_scope() {
                x100_core::credential::VaultScope::Global => "global",
                x100_core::credential::VaultScope::Project(_) => "project",
            };
            secrets.push(serde_json::json!({
                "reference": cred.reference,
                "name": cred.name,
                "vault": scope,
                "hosts": cred.scope.hosts,
                "commands": cred.scope.commands,
            }));
        }
    }
    Ok(Plan {
        reply: Some(serde_json::json!({ "secrets": secrets }).to_string()),
        ..Plan::default()
    })
}

/// Operational (Tier 1) project settings updatable by chief or managers: name, intent, preview,
/// and remote_repo. Guardrail settings remain builder-only.
pub(super) fn update_project_settings(
    at: &At,
    name: Option<&str>,
    intent: Option<&str>,
    preview: Option<&str>,
    remote_repo: Option<bool>,
) -> Result<Plan, Refusal> {
    let name = name.map(str::trim);
    let intent = intent.map(str::trim);
    let preview = preview.map(str::trim);
    if name.is_none() && intent.is_none() && preview.is_none() && remote_repo.is_none() {
        return Err("provide at least one of `name`, `intent`, `preview`, or `remote_repo`".into());
    }
    if name.is_some_and(str::is_empty) {
        return Err("`name` cannot be empty".into());
    }
    if intent.is_some_and(str::is_empty) {
        return Err("`intent` cannot be empty".into());
    }
    if preview.is_some_and(str::is_empty) {
        return Err("`preview` cannot be empty".into());
    }
    let mut events = Vec::new();
    if name.is_some() || intent.is_some() {
        let Some(current) = &at.project.identity else {
            return Err(
                "the project is not set up yet: the chief sets the initial name and intent with \
                 `set_up_project`"
                    .into(),
            );
        };
        let next = x100_core::project::Identity {
            name: name.unwrap_or(&current.name).to_owned(),
            intent: intent.unwrap_or(&current.intent).to_owned(),
        };
        if next != *current {
            events.push((Actor::Agent(at.id()), ProjectEvent::Renamed(next)));
        }
    }
    if let Some(url) = preview {
        events.push((
            Actor::Agent(at.id()),
            ProjectEvent::PreviewSet {
                url: url.to_owned(),
            },
        ));
    }
    match remote_repo {
        Some(true) => {
            if at.project.code_dir.is_none() {
                return Err("the project has no code yet: set it up first".into());
            }
            x100_integrations::Integrations::can_enable_remote_repo(at.ctx.settings)?;
            if at.project.settings.remote_repo
                && let Some(repo) = &at.project.repository
            {
                return Ok(Plan {
                    events,
                    reply: Some(
                        serde_json::json!({
                            "remote_repo": true,
                            "repository": repo,
                            "auto_sync": true,
                        })
                        .to_string(),
                    ),
                    ..Plan::default()
                });
            }
            return Ok(Plan {
                remote_repo: Some(super::RemoteRepoJob {
                    extra_events: events,
                }),
                ..Plan::default()
            });
        }
        Some(false) => {
            events.push((
                Actor::Agent(at.id()),
                ProjectEvent::SettingChanged(x100_core::project::SettingChange::RemoteRepo(false)),
            ));
        }
        None => {}
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}
