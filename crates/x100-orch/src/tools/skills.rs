use x100_core::event::Seq;
use x100_core::fold::{DaemonState, Project};
use x100_core::skill::{SkillChange, SkillName};

use super::{At, Plan, Refusal};

pub(crate) const SEARCH_DEFAULT: usize = 10;
pub(crate) const SEARCH_MAX: usize = 50;
pub(crate) const QUERY_WORDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecallPlan {
    LoadSkill {
        name: SkillName,
        hidden: &'static [&'static str],
        references: Vec<&'static str>,
    },
    Activity {
        task: Option<x100_core::id::TaskId>,
    },
    SearchLog {
        query: String,
        limit: usize,
    },
    ReadLog {
        from: Seq,
        to: u64,
    },
    CommitSkill {
        change: SkillChange,
    },
}

fn plan(recall: RecallPlan) -> Plan {
    Plan {
        recall: Some(recall),
        ..Plan::default()
    }
}

fn query(text: &str) -> Result<(), Refusal> {
    if text.split_whitespace().next().is_none() {
        return Err("the query has no words".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reference {
    Workflow,
    Models,
    Specs,
    Activity,
}

impl Reference {
    const ALL: [Reference; 4] = [
        Reference::Workflow,
        Reference::Models,
        Reference::Specs,
        Reference::Activity,
    ];

    fn name(self) -> &'static str {
        match self {
            Reference::Workflow => "x100:workflow",
            Reference::Models => "x100:models",
            Reference::Specs => "x100:specs",
            Reference::Activity => "x100:activity",
        }
    }

    fn is_open_to(self, at: &At) -> bool {
        match self {
            Reference::Workflow => true,
            Reference::Models | Reference::Activity => {
                at.purpose() != x100_core::run::RunPurpose::Review
            }
            Reference::Specs => at.state.specs_on(),
        }
    }

    fn read(self, at: &At) -> Result<Plan, Refusal> {
        let reply = match self {
            Reference::Workflow => {
                let guide = crate::pack::workflow(at.state, at.purpose(), at.is_lead());
                match at.ctx.daemon.filter(|_| Reference::Models.is_open_to(at)) {
                    Some(daemon) => {
                        format!("{guide}\n{}", format_allowed_models(daemon, at.project))
                    }
                    None => guide,
                }
            }
            Reference::Models => {
                let daemon = at.ctx.daemon.ok_or("no model catalogue is available")?;
                format_allowed_models(daemon, at.project)
            }
            Reference::Specs => {
                let git =
                    crate::ctx::git_of(at.state).ok_or("no project directory is available")?;
                crate::pack::specs_section(at.state, at.id(), at.lease_task(), &git)
                    .ok_or("could not read the project's specs")?
            }
            Reference::Activity => {
                return Ok(plan(RecallPlan::Activity {
                    task: at
                        .lease_task()
                        .or_else(|| at.state.current_task(at.id()).map(|t| t.task.id)),
                }));
            }
        };
        Ok(Plan {
            reply: Some(reply),
            ..Plan::default()
        })
    }
}

pub(crate) fn load_skill(at: &At, asked: &SkillName) -> Result<Plan, Refusal> {
    let reference = Reference::ALL.into_iter().find(|r| r.name() == asked.0);
    if let Some(open) = reference.filter(|r| r.is_open_to(at)) {
        return open.read(at);
    }
    let name = match asked.0.strip_prefix("x100:") {
        Some(skill) if reference.is_none() => SkillName(skill.to_owned()),
        _ => asked.clone(),
    };
    Ok(plan(RecallPlan::LoadSkill {
        name,
        hidden: crate::pack::hidden_skills(at.is_lead()),
        references: Reference::ALL
            .into_iter()
            .filter(|r| r.is_open_to(at))
            .map(Reference::name)
            .collect(),
    }))
}

pub(crate) fn search_log(_at: &At, text: &str, limit: Option<u32>) -> Result<Plan, Refusal> {
    query(text)?;
    let limit = limit
        .map_or(SEARCH_DEFAULT, |l| l as usize)
        .clamp(1, SEARCH_MAX);
    Ok(plan(RecallPlan::SearchLog {
        query: text.to_owned(),
        limit,
    }))
}

fn format_allowed_models(d: &DaemonState, project: &Project) -> String {
    let mut lines = Vec::new();
    for h in d
        .harnesses()
        .filter(|h| project.settings.allowed.contains(&h.id))
    {
        let models: Vec<_> = h
            .models
            .iter()
            .map(|m| {
                format!(
                    "{} ({}, {})",
                    m.model.0,
                    m.tier.name(),
                    m.levels
                        .iter()
                        .map(|(effort, _)| format!("{effort:?}").to_lowercase())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect();
        let provider = h
            .kind
            .provider()
            .and_then(|p| serde_json::to_value(p).ok())
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| h.kind.name().to_owned());
        let label = match &h.label {
            Some(l) => format!("{}, {l}", h.kind.name()),
            None => h.kind.name().to_owned(),
        };
        lines.push(format!(
            "- provider `{provider}` ({label}, harness `{}`): {}",
            h.id,
            models.join(", ")
        ));
    }
    format!(
        "Allowed models and efforts for `models` on `delegate`. Follow the builder’s model choices and pass them down. Pick stronger models for hard architecture, security, concurrency or merge work. Include alternatives on other allowed harnesses so the task can fail over.\n{}",
        lines.join("\n")
    )
}
