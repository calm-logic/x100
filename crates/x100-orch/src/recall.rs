use std::path::Path;

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task::TaskEvent;
use x100_skills::{Skills, format_loaded};
use x100_store::ProjectStore;

use crate::tools::{RecallPlan, who};

pub(crate) struct Done {
    pub events: Vec<ProjectEvent>,
    pub reply: String,
}

pub(crate) fn ensure_library(data_dir: &Path) {
    if let Err(e) = Skills::library(data_dir).ensure_library() {
        eprintln!("x100: could not seed the skills library: {e}");
    }
}

type Hit = (Envelope<ProjectEvent>, &'static str, String);

const SNIPPET: usize = 400;
const PAGE: usize = 200;

pub(crate) fn run(
    store: &ProjectStore,
    data_dir: &Path,
    agent: AgentId,
    plan: &RecallPlan,
) -> Result<Done, String> {
    let skills = Skills::for_project(data_dir, &store.dir);
    let fail = |e: x100_skills::Error| e.to_string();
    match plan {
        RecallPlan::LoadSkill { name } => {
            let _ = skills.ensure_library();
            let loaded = skills.resolve(name).map_err(fail)?;
            let reply = format_loaded(&loaded);
            Ok(Done {
                events: vec![ProjectEvent::SkillLoaded {
                    agent,
                    skill: loaded.name,
                    origin: loaded.origin,
                    version: loaded.version,
                    revision: loaded.revision,
                }],
                reply,
            })
        }
        RecallPlan::ReadLog { from, to } => crate::reflect::read_log(store, *from, *to),
        RecallPlan::CommitSkill { change } => crate::reflect::commit(&skills, change),
        RecallPlan::SearchLog { query, limit } => {
            let hits = search_log(store, query, *limit)?;
            let reply = if hits.is_empty() {
                "Nothing in the log has all of those words.".to_owned()
            } else {
                let terms = terms(query);
                store.log.with_state(|state| {
                    hits.iter()
                        .map(|(e, kind, text)| {
                            format!(
                                "#{} at {} {} {}: {}",
                                e.seq.0,
                                e.at.as_millis(),
                                kind,
                                by(state, e),
                                snippet(text, &terms)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            };
            Ok(Done {
                events: Vec::new(),
                reply,
            })
        }
    }
}

fn terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .take(crate::tools::QUERY_WORDS)
        .map(str::to_lowercase)
        .collect()
}

fn search_log(store: &ProjectStore, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
    let terms = terms(query);
    let words: Vec<&str> = terms.iter().map(String::as_str).collect();
    let mut found = Vec::new();
    let mut before: Option<Seq> = None;
    loop {
        let page = store
            .log
            .matching(&words, before, PAGE)
            .map_err(|e| format!("the log could not be searched: {e}"))?;
        let Some(last) = page.last().map(|e| e.seq) else {
            break;
        };
        let more = page.len() == PAGE;
        before = Some(last);
        for e in page {
            if !matches!(
                &e.event,
                ProjectEvent::Created { .. }
                    | ProjectEvent::Renamed(_)
                    | ProjectEvent::ObjectiveSet { .. }
                    | ProjectEvent::Round { .. }
            ) {
                continue;
            }
            let Some((kind, text)) = readable(&e.event) else {
                continue;
            };
            let lower = text.to_lowercase();
            if terms.iter().all(|t| lower.contains(t.as_str())) {
                found.push((e, kind, text));
                if found.len() == limit {
                    return Ok(found);
                }
            }
        }
        if !more {
            break;
        }
    }
    Ok(found)
}

pub(crate) fn readable(event: &ProjectEvent) -> Option<(&'static str, String)> {
    Some(match event {
        ProjectEvent::MessageSent(m) => ("message", m.body.clone()),
        ProjectEvent::TaskOpened { task, .. } => {
            ("task", format!("{} {}: {}", task.id, task.title, task.ask))
        }
        ProjectEvent::Task { task, event } => match event {
            TaskEvent::Cancelled { reason } => ("cancelled", format!("{task}: {reason}")),
            TaskEvent::Reported(r) => ("report", format!("on {task}: {}", r.summary)),
            TaskEvent::ProgressNoted(p) => ("progress", format!("on {task}: {}", p.note)),
            TaskEvent::Reviewed(x100_core::task::Verdict::SendBack { note, .. }) => {
                ("sent back", format!("{task}: {note}"))
            }
            TaskEvent::MergeFailed { conflict, .. } => {
                ("merge failed", format!("{task}: {conflict}"))
            }
            _ => return None,
        },
        ProjectEvent::SpecWritten(s) => ("spec", s.body.clone()),
        ProjectEvent::EnvironmentHttpConfigured {
            environment,
            capability,
        } => (
            "environment HTTP",
            format!(
                "{} on {environment}",
                if capability.is_some() {
                    "configured"
                } else {
                    "removed"
                }
            ),
        ),
        ProjectEvent::EnvironmentAdded(env) if env.http.is_some() => (
            "environment HTTP",
            format!("{} added with HTTP configured", env.id),
        ),
        ProjectEvent::ActionProposed(action)
            if matches!(
                &action.request,
                x100_core::action::Request::EnvironmentHttp(_)
            ) =>
        {
            (
                "environment HTTP",
                format!("operation {} proposed", action.id),
            )
        }
        ProjectEvent::Renamed(i) => ("project", format!("{}: {}", i.name, i.intent)),
        ProjectEvent::ObjectiveSet { objective, .. } => (
            "objective",
            format!(
                "the builder set the objective, {}, in rounds of {}; its command and files are \
                 hidden",
                crate::rounds::direction(objective),
                crate::rounds::dollars(objective.round_budget)
            ),
        ),
        ProjectEvent::Round {
            round,
            event: x100_core::objective::RoundEvent::Scored(s),
        } => (
            "score",
            format!(
                "round {round}: {}; best {}; {} spent in all; {}",
                s.outcome
                    .score()
                    .map_or_else(|| "no score".to_owned(), |sc| sc.to_string()),
                s.best.map_or_else(|| "none".to_owned(), |b| b.to_string()),
                crate::rounds::dollars(s.spent),
                s.summary.join("; ")
            ),
        ),
        _ => return None,
    })
}

fn by(state: &x100_core::fold::ProjectState, e: &Envelope<ProjectEvent>) -> String {
    match &e.event {
        ProjectEvent::MessageSent(m) => match m.route {
            Route::BuilderToCeo => "from the builder to the project lead".into(),
            Route::CeoToBuilder => "from the project lead to the builder".into(),
            Route::DaemonToBuilder => "from the daemon to the builder".into(),
            Route::BuilderToAgent { to } => {
                format!("from the builder to {}", who(state, Party::Agent(to)))
            }
            Route::Between { from, to } => format!(
                "from {} to {}",
                who(state, Party::Agent(from)),
                who(state, Party::Agent(to))
            ),
        },
        _ => match e.by {
            x100_core::party::Actor::Builder => "by the builder".into(),
            x100_core::party::Actor::Agent(a) => format!("by {}", who(state, Party::Agent(a))),
            x100_core::party::Actor::Daemon => "by the daemon".into(),
        },
    }
}

fn snippet(text: &str, terms: &[String]) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.len() <= SNIPPET {
        return flat;
    }
    let lower = flat.to_lowercase();
    let at = terms
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .map_or(0, |byte| lower[..byte].chars().count());
    let start = at.saturating_sub(SNIPPET / 4);
    let end = (start + SNIPPET).min(chars.len());
    let mut out: String = chars[start..end].iter().collect();
    if start > 0 {
        out.insert_str(0, "...");
    }
    if end < chars.len() {
        out.push_str("...");
    }
    out
}
