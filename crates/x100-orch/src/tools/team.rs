//! The chief's `form_team`, `set_effort` and `set_budget`, and the tools that write the project's
//! records: `write_spec`, `add_file` and `set_preview`.

use std::collections::BTreeSet;

use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::harness::DriverPin;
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
        let driver = validate_driver(at, lead.driver.as_ref())?;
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
                driver,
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

/// Checks that an optional harness/provider/model pin matches a model some allowed harness offers
/// (when daemon harness metadata is present), and normalizes an empty pin to `None`.
pub(super) fn validate_driver(
    at: &At,
    pin: Option<&DriverPin>,
) -> Result<Option<DriverPin>, Refusal> {
    let Some(pin) = pin.cloned().and_then(DriverPin::normalized) else {
        return Ok(None);
    };
    let allowed = &at.project.settings.allowed;
    if let Some(daemon) = at.ctx.daemon {
        let offered = || daemon.harnesses().filter(|h| allowed.contains(&h.id));
        let matched = offered().any(|h| h.models.iter().any(|m| pin.matches(h, &m.model)));
        if !matched {
            let choices: Vec<String> = offered()
                .filter(|h| !h.models.is_empty())
                .map(|h| {
                    let prov = h
                        .kind
                        .provider()
                        .and_then(|p| serde_json::to_value(p).ok())
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_else(|| h.kind.name().to_owned());
                    let models: Vec<&str> = h.models.iter().map(|m| m.model.0.as_str()).collect();
                    format!("{prov} ({}): {}", h.id, models.join(", "))
                })
                .collect();
            return Err(if choices.is_empty() {
                "no harnesses or models are allowed in this project".into()
            } else {
                format!(
                    "that harness/model selection is not allowed in this project. Allowed: {}",
                    choices.join("; ")
                )
            });
        }
    } else if let Some(h) = pin.harness
        && !allowed.contains(&h)
    {
        // Without the daemon's harnesses nothing says which models a harness offers, so only
        // the harness is checked.
        return Err(format!("harness {h} is not allowed in this project"));
    }
    Ok(Some(pin))
}

pub(super) fn set_driver(
    at: &At,
    agent: AgentId,
    driver: Option<DriverPin>,
) -> Result<Plan, Refusal> {
    at.live_agent(agent)?;
    if !at.is_ceo() && !is_under(&at.project.team, at.id(), agent) {
        return Err(
            "a lead may only set the harness/model of workers under it; ask the chief to \
             configure other agents"
                .into(),
        );
    }
    let driver = validate_driver(at, driver.as_ref())?;
    let event = ProjectEvent::Agent {
        agent,
        event: AgentEvent::DriverSet(driver),
    };
    Ok(one(at, event))
}

/// True if `agent` sits strictly below `ancestor` in `team`.
fn is_under(team: &x100_core::team::Team, ancestor: AgentId, agent: AgentId) -> bool {
    let mut cur = team.parent(agent);
    let mut hops = 0;
    while let Some(p) = cur {
        if p == ancestor {
            return true;
        }
        hops += 1;
        if hops > 64 {
            break;
        }
        cur = team.parent(p);
    }
    false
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
    driver: Option<&DriverPin>,
) -> Result<Plan, Refusal> {
    if !at.project.is_initialized() {
        return Err(super::setup::uninitialized(at));
    }
    let role = role.trim();
    if role.is_empty() {
        return Err("a new worker needs a role".into());
    }
    if effort.is_some() && !at.is_ceo() {
        return Err(
            "a new worker inherits your effort range: leave `effort` out. The chief changes a \
             worker's range with `set_effort`"
                .into(),
        );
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
    let driver = validate_driver(at, driver)?;
    let id = new_id(at.ctx.clock, AgentId::new);
    let position = Position::Worker {
        parent: at.id(),
        effort,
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
        driver,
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
