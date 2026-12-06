mod given;
mod start;

pub(crate) use start::{at_score, reflect, schedule_job, scheduled, started};

use x100_core::event::{ProjectEvent, Seq};
use x100_core::skill::{SkillChange, SkillName, SkillScope};
use x100_skills::Skills;
use x100_store::ProjectStore;

use crate::recall::{Done, readable};
use crate::tools::{READ_LOG_MAX, who};

const RECORD_CHARS: usize = 600;

pub(crate) fn read_log(store: &ProjectStore, from: Seq, to: u64) -> Result<Done, String> {
    let wanted = (to + 1 - from.0).min(READ_LOG_MAX);
    let events = store
        .log
        .read_after(Some(Seq(from.0 - 1)), wanted as usize)
        .map_err(|e| format!("the log could not be read: {e}"))?;
    let shown = events.last().map_or(from.0, |e| e.seq.0);
    let mut lines: Vec<String> = store.log.with_state(|state| {
        events
            .iter()
            .map(|e| {
                let by = match e.by {
                    x100_core::party::Actor::Builder => "the builder".to_owned(),
                    x100_core::party::Actor::Daemon => "the daemon".to_owned(),
                    x100_core::party::Actor::Agent(a) => {
                        who(state, x100_core::party::Party::Agent(a))
                    }
                };
                let what = match readable(&e.event) {
                    Some((kind, text)) => format!("{kind}: {text}"),
                    None => clip(&serde_json::to_string(&e.event).unwrap_or_default()),
                };
                format!("#{} at {} by {by}: {what}", e.seq.0, e.at.as_millis())
            })
            .collect()
    });
    if shown < to {
        lines.push(format!(
            "(more: call read_log again from {} to read on)",
            shown + 1
        ));
    }
    Ok(Done {
        events: Vec::new(),
        reply: lines.join("\n"),
    })
}

fn clip(text: &str) -> String {
    if text.chars().count() <= RECORD_CHARS {
        return text.to_owned();
    }
    let cut: String = text.chars().take(RECORD_CHARS).collect();
    format!("{cut}...")
}

#[cfg(test)]
#[test]
fn the_chiefs_log_summarizes_environment_http_configuration() {
    use std::sync::Arc;
    use x100_core::environment::http::{AuthHeaderTemplate, HttpCapability};
    use x100_core::id::{CredentialRef, EnvironmentId};
    use x100_core::party::Actor;

    let tmp = tempfile::tempdir().unwrap();
    let f = x100_core::testing::fernleaf();
    let store = ProjectStore::open(
        tmp.path(),
        Arc::new(x100_core::time::FakeClock::new(f.log[0].at)),
    )
    .unwrap();
    store
        .log
        .append(f.log[0].by, f.log[0].event.clone())
        .unwrap();
    let environment = EnvironmentId::local();
    let reference = CredentialRef::from_u128(42);
    let event = store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::EnvironmentHttpConfigured {
                environment,
                capability: Some(Box::new(HttpCapability {
                    base_url: "https://private-origin.example".into(),
                    credential: Some(reference),
                    auth_header_template: Some(AuthHeaderTemplate {
                        name: "authorization".into(),
                        template: "Bearer {credential}".into(),
                    }),
                    allowed_addresses: ["192.0.2.12".parse().unwrap()].into(),
                    ..Default::default()
                })),
            },
        )
        .unwrap();
    let reply = read_log(&store, event.seq, event.seq.0).unwrap().reply;
    assert!(
        reply.contains(&format!("environment HTTP: configured on {environment}")),
        "{reply}"
    );
    for field in [
        reference.to_string().as_str(),
        "Bearer",
        "192.0.2.12",
        "private-origin",
    ] {
        assert!(!reply.contains(field), "{reply}");
    }
}

fn failed(e: x100_skills::Error) -> String {
    e.to_string()
}

pub(crate) fn commit(skills: &Skills, change: &SkillChange) -> Result<Done, String> {
    let _ = skills.ensure_library();
    let (name, body, new) = match change {
        SkillChange::EditSkill { name, body } => (name, body, false),
        SkillChange::NewSkill { name, body } => (name, body, true),
    };
    skill_exists(skills, name, new)?;
    let base_rev = match skills.read_scope(SkillScope::Project, name) {
        Ok(s) => s.revision,
        Err(x100_skills::Error::NotFound(_)) => None,
        Err(e) => return Err(failed(e)),
    };
    let message = format!("skill {}: reflection's change", name.0);
    let (version, commit) = skills
        .write(
            SkillScope::Project,
            name,
            body,
            base_rev.as_ref(),
            &message,
        )
        .map_err(failed)?
        .ok_or_else(|| format!("{} already says that", name.0))?;
    let reply = serde_json::json!({
        "committed": name.0,
        "scope": "project",
        "version": version.0,
        "commit": commit.0,
    })
    .to_string();
    Ok(Done {
        events: vec![ProjectEvent::SkillCommitted {
            scope: SkillScope::Project,
            skill: name.clone(),
            version,
            commit,
        }],
        reply,
    })
}

pub(crate) fn skill_exists(skills: &Skills, name: &SkillName, new: bool) -> Result<(), String> {
    match (skills.resolve(name), new) {
        (Ok(_), false) | (Err(x100_skills::Error::NotFound(_)), true) => Ok(()),
        (Ok(_), true) => Err(format!(
            "there is a skill {} already: propose an edit of it",
            name.0
        )),
        (Err(x100_skills::Error::NotFound(_)), false) => Err(format!(
            "there is no skill {} to edit: propose it as a new skill",
            name.0
        )),
        (Err(e), _) => Err(failed(e)),
    }
}
