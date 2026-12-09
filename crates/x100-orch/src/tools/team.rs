use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::harness::ModelChoice;
use x100_core::id::FileId;
use x100_core::party::{Actor, Party};

use super::{At, Plan, Refusal};
use crate::ids::new_id;

fn one(at: &At, event: ProjectEvent) -> Plan {
    Plan {
        events: vec![(Actor::Agent(at.id()), event)],
        ..Plan::default()
    }
}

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

pub(crate) const READ_TEXT_MAX: u64 = 256 * 1024;
pub(crate) const READ_IMAGE_MAX: u64 = 5 * 1024 * 1024;
const READ_IMAGES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

pub(crate) fn read_as_image(file: &FileRef) -> bool {
    READ_IMAGES.contains(&file.media_type.as_str())
}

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

pub(super) fn list_secrets(at: &At) -> Result<Plan, Refusal> {
    let mut secrets: Vec<serde_json::Value> = Vec::new();
    if let Some(daemon) = at.ctx.daemon {
        for rec in daemon.credentials() {
            let cred = &rec.credential;
            let allowed = match at.ctx.project_id {
                Some(pid) => cred.visible_to(pid),
                None => matches!(cred.vault, x100_core::credential::VaultScope::Global),
            };
            if !allowed {
                continue;
            }
            let scope = match cred.vault {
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
        let current = &at.project.identity;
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
