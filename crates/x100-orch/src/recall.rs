//! Doing what a memory call planned: reading and writing notes and skills through `x100-memory`,
//! and searching the log's text. It runs under the project's writer lock, on a blocking thread,
//! before the call's events are appended, and returns the events it caused and what the driver
//! reads.
//!
//! Every file goes through `x100-memory`. The log is searched here because it is x100-store's,
//! and a search is a read, so it changes nothing.

use std::path::Path;

use serde_json::json;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task::TaskEvent;
use x100_core::time::Timestamp;
use x100_core::transcript::{Item, Pos};
use x100_memory::{Memory, Target};
use x100_store::ProjectStore;

use crate::tools::{MemoryPlan, who};

/// What a memory call did: events to append, and the reply.
pub(crate) struct Done {
    pub events: Vec<ProjectEvent>,
    pub reply: String,
}

/// Makes the project's shared skills repository, with the built-in skills, if it has a code
/// directory and no such repository yet, and records each skill written as a committed change. A
/// repository already there costs one look. Blocks; takes the project's writer lock only to
/// append.
pub(crate) fn ensure_shared(ctx: &crate::ctx::ProjectCtx) {
    let Some(dir) = ctx.git().map(|g| g.project_dir().to_owned()) else {
        return;
    };
    match Memory::new(&dir).ensure_shared() {
        Ok(seeded) if !seeded.is_empty() => {
            let events = seeded
                .into_iter()
                .map(|s| {
                    (
                        x100_core::party::Actor::Daemon,
                        ProjectEvent::SkillCommitted {
                            skill: s.skill,
                            version: s.version,
                            commit: s.commit,
                            trial: None,
                        },
                    )
                })
                .collect();
            if let Err(e) = ctx.writer().append(events) {
                eprintln!("x100: could not record the built-in skills: {e}");
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("x100: could not make the shared skills repository: {e}"),
    }
}

/// How much of one event a search result shows, in characters.
const SNIPPET: usize = 400;
const PAGE: usize = 200;

pub(crate) fn run(
    store: &ProjectStore,
    code_dir: &Path,
    agent: AgentId,
    plan: &MemoryPlan,
    now: Timestamp,
) -> Result<Done, String> {
    let memory = Memory::new(code_dir);
    let fail = |e: x100_memory::Error| e.to_string();
    match plan {
        MemoryPlan::Remember {
            note,
            body,
            sources,
        } => {
            let (name, commit) = memory
                .remember(agent, note, body, sources, now)
                .map_err(fail)?;
            let reply = json!({ "note": name, "commit": commit.0 }).to_string();
            Ok(Done {
                events: vec![ProjectEvent::MemoryWritten {
                    agent,
                    note: name,
                    commit,
                }],
                reply,
            })
        }
        MemoryPlan::ReadNote { note } => {
            let read = memory.note(agent, note).map_err(fail)?;
            let cites = if read.sources.is_empty() {
                String::new()
            } else {
                let list: Vec<String> = read.sources.iter().map(|s| s.0.to_string()).collect();
                format!(", drawn from log events {}", list.join(", "))
            };
            let reply = format!(
                "Note {} (written at {}{cites}):\n\n{}",
                read.name.0,
                read.written.as_millis(),
                read.body
            );
            Ok(Done {
                events: vec![ProjectEvent::NoteRead {
                    agent,
                    note: read.name,
                    commit: read.commit,
                }],
                reply,
            })
        }
        MemoryPlan::SearchNotes { query } => {
            let hits = memory.search_notes(agent, query, 20).map_err(fail)?;
            let reply = if hits.is_empty() {
                "No note of yours says all of those words.".to_owned()
            } else {
                hits.iter()
                    .map(|h| format!("- {}: {}", h.name.0, h.summary))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok(Done {
                events: Vec::new(),
                reply,
            })
        }
        MemoryPlan::LoadSkill { skill } => {
            let loaded = memory.skill(skill, &Target::Main).map_err(fail)?;
            Ok(Done {
                events: vec![ProjectEvent::SkillLoaded {
                    agent,
                    skill: loaded.skill,
                    version: loaded.version,
                }],
                reply: loaded.text,
            })
        }
        MemoryPlan::ReadMemories {
            agent: whose,
            reads,
        } => {
            let notes = memory.notes(*whose).map_err(fail)?;
            let reply = if notes.is_empty() {
                format!("{whose} has no notes.")
            } else {
                notes
                    .iter()
                    .map(|n| {
                        let list: Vec<String> = n.sources.iter().map(|s| s.0.to_string()).collect();
                        let used = match reads.get(&n.name).copied().unwrap_or(0) {
                            0 => "never opened".to_owned(),
                            1 => "opened once".to_owned(),
                            k => format!("opened {k} times"),
                        };
                        format!(
                            "## {} (written at {}, cites events [{}], {used})\n\n{}",
                            n.name.0,
                            n.written.as_millis(),
                            list.join(", "),
                            n.body
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            };
            // A reflection's reading is not the agent using its notes.
            Ok(Done {
                events: Vec::new(),
                reply,
            })
        }
        MemoryPlan::ReadLog { from, to } => crate::reflect::read_log(store, *from, *to),
        MemoryPlan::Correct {
            agent: whose,
            note,
            body,
            sources,
        } => crate::reflect::correct(&memory, *whose, note, body, sources, now),
        MemoryPlan::Commit { change } => crate::reflect::commit(&memory, change, now),
        MemoryPlan::SearchLog {
            query,
            limit,
            agents,
        } => {
            let hits = search_log(store, query, *limit, agents)?;
            let reply = if hits.is_empty() {
                "Nothing in the log or the agents' transcripts has all of those words.".to_owned()
            } else {
                let terms = terms(query);
                store.log.with_state(|state| {
                    hits.iter()
                        .map(|found| match found {
                            Found::Event(e, kind, text) => format!(
                                "#{} at {} {} {}: {}",
                                e.seq.0,
                                e.at.as_millis(),
                                kind,
                                by(state, e),
                                snippet(text, &terms)
                            ),
                            Found::Wrote { agent, at, text } => format!(
                                "at {} {} wrote in its transcript: {}",
                                at.as_millis(),
                                who(state, Party::Agent(*agent)),
                                snippet(text, &terms)
                            ),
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

/// What a search found: an event of the log, or a line an agent wrote in its transcript. A line
/// of a transcript has no sequence number, so it is cited by its agent and its time.
enum Found {
    Event(Box<Envelope<ProjectEvent>>, &'static str, String),
    Wrote {
        agent: AgentId,
        at: Timestamp,
        text: String,
    },
}

impl Found {
    fn at(&self) -> Timestamp {
        match self {
            Found::Event(e, ..) => e.at,
            Found::Wrote { at, .. } => *at,
        }
    }
}

/// Whether `text` has every one of the query's words, checked in the prose: the stored text also
/// holds keys and ids.
fn includes(terms: &[String], text: &str) -> bool {
    let lower = text.to_lowercase();
    terms.iter().all(|t| lower.contains(t.as_str()))
}

/// The newest events whose words include every one of the query's, among the kinds that carry
/// what people and agents wrote, and the newest lines the agents wrote in their transcripts. The
/// calls an agent made are left out: what they did is in the events they caused, and a search
/// would otherwise find itself. The newest `limit` of both, newest first.
fn search_log(
    store: &ProjectStore,
    query: &str,
    limit: usize,
    agents: &[AgentId],
) -> Result<Vec<Found>, String> {
    let terms = terms(query);
    let mut found = log_hits(store, &terms, limit)?;
    found.extend(transcript_hits(store, &terms, agents)?);
    found.sort_by_key(|f| std::cmp::Reverse(f.at()));
    found.truncate(limit);
    Ok(found)
}

/// The newest `limit` events the query's words are in, newest first.
fn log_hits(store: &ProjectStore, terms: &[String], limit: usize) -> Result<Vec<Found>, String> {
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
            let Some((kind, text)) = readable(&e.event) else {
                continue;
            };
            if includes(terms, &text) {
                found.push(Found::Event(Box::new(e), kind, text));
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

/// Every line the agents wrote in their transcripts that has the query's words. The text the
/// model wrote is what an agent said; the start packs and tool results are not searched.
fn transcript_hits(
    store: &ProjectStore,
    terms: &[String],
    agents: &[AgentId],
) -> Result<Vec<Found>, String> {
    let mut found = Vec::new();
    for &agent in agents {
        let mut after: Option<Pos> = None;
        loop {
            let page = store
                .transcripts
                .read(agent, after, PAGE)
                .map_err(|e| format!("the transcripts could not be searched: {e}"))?;
            let more = page.len() == PAGE;
            for (pos, entry) in page {
                after = Some(pos);
                if let Item::Text { text } = entry.item
                    && includes(terms, &text)
                {
                    found.push(Found::Wrote {
                        agent,
                        at: entry.at,
                        text,
                    });
                }
            }
            if !more {
                break;
            }
        }
    }
    Ok(found)
}

/// What an event says in words, for the kinds a search covers.
pub(crate) fn readable(event: &ProjectEvent) -> Option<(&'static str, String)> {
    Some(match event {
        ProjectEvent::MessageSent(m) => ("message", m.body.clone()),
        ProjectEvent::TaskOpened { task, .. } => {
            ("task", format!("{} {}: {}", task.id, task.title, task.ask))
        }
        ProjectEvent::Task { task, event } => match event {
            TaskEvent::Discarded { reason } => ("discarded", format!("{task}: {reason}")),
            TaskEvent::Reported(r) => ("report", format!("on {task}: {}", r.summary)),
            TaskEvent::ProgressNoted(p) => ("progress", format!("on {task}: {}", p.note)),
            TaskEvent::Reviewed(x100_core::task::Verdict::SendBack { note, .. }) => {
                ("sent back", format!("{task}: {note}"))
            }
            TaskEvent::MergeFailed { conflict } => ("merge failed", format!("{task}: {conflict}")),
            _ => return None,
        },
        ProjectEvent::SpecWritten(s) => ("spec", s.body.clone()),
        ProjectEvent::SetUp(i) | ProjectEvent::Renamed(i) => {
            ("project", format!("{}: {}", i.name, i.intent))
        }
        // Never the command: it is the builder's and hidden from every agent.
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
            Route::BuilderToCeo => "from the builder to the chief".into(),
            Route::CeoToBuilder => "from the chief to the builder".into(),
            Route::DaemonToBuilder => "from the daemon to the builder".into(),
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

/// About `SNIPPET` characters of `text` around the first term in it.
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use x100_core::testing::fernleaf;
    use x100_core::time::{Clock, FakeClock};
    use x100_core::transcript::{Entry, Item};
    use x100_store::ProjectStore;

    use super::*;

    /// Searching the agents' transcripts finds what they wrote, cited by agent and time, and only
    /// the agents the search names. The words are ones no event of the fixture has.
    #[test]
    fn search_log_finds_what_an_agent_wrote_in_its_transcript() {
        let f = fernleaf();
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeClock::new(f.log[0].at);
        let clock: Arc<dyn Clock> = Arc::new(fake.clone());
        let store = ProjectStore::open(dir.path(), Arc::clone(&clock)).unwrap();
        for e in &f.log {
            fake.set(e.at).unwrap();
            store.log.append(e.by, e.event.clone()).unwrap();
        }
        let wrote = |text: &str| Entry {
            at: f.log[0].at,
            driver: f.backend_driver,
            item: Item::Text { text: text.into() },
        };
        store
            .transcripts
            .append(f.tech, wrote("The waitlist table needs a unique key."))
            .unwrap();
        store
            .transcripts
            .append(f.research, wrote("Three plant shops, none of them ours."))
            .unwrap();

        let all = [f.tech, f.research];
        let hits = search_log(&store, "unique key", 10, &all).unwrap();
        assert_eq!(hits.len(), 1, "one line of a transcript has the words");
        assert!(
            matches!(&hits[0], Found::Wrote { agent, text, .. }
                if *agent == f.tech && text.contains("unique key")),
            "found by its agent"
        );

        // A search that names no agent does not read transcripts, so the same words find nothing.
        assert!(
            search_log(&store, "unique key", 10, &[])
                .unwrap()
                .is_empty()
        );
        // The limit holds across the log and the transcripts together.
        assert_eq!(search_log(&store, "unique key", 1, &all).unwrap().len(), 1);
    }
}
