//! The memory and log tools: `remember`, `read_note`, `search_notes`, `load_skill`,
//! `search_log` and the CEO's `read_memories`, and the file and log work of reflection's
//! `read_log` and `propose_change` ([`super::reflect`]). What they do is read or write files and the log's
//! text, which a pure planner cannot, so the planner only checks what the folded state decides and
//! names the work in a [`MemoryPlan`]. The desk runs it ([`crate::recall`]) before it appends, since
//! the commit it makes goes into the event.

use std::time::Duration;

use serde_json::json;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::memory::{NoteName, SkillRef, SkillScope};
use x100_core::party::Actor;
use x100_core::scratchpad::{
    SCRATCH_ENTRIES, SCRATCH_ENTRY_CHARS, SCRATCH_TOTAL_CHARS, SCRATCH_TTL_DEFAULT,
    SCRATCH_TTL_MAX, ScratchEntry, ScratchId,
};
use x100_core::time::Timestamp;
use x100_memory::Memory;

use super::{At, Plan, Refusal};

/// How many matches `search_log` returns when it is not told, and the most it ever does.
pub(crate) const SEARCH_DEFAULT: usize = 10;
pub(crate) const SEARCH_MAX: usize = 50;
/// Words in a query that count, so a pasted paragraph is not a query of a hundred terms.
pub(crate) const QUERY_WORDS: usize = 8;

/// What the desk does for a memory call that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemoryPlan {
    Remember {
        note: NoteName,
        body: String,
        sources: Vec<Seq>,
        /// The free name the agent gave, when it was not a valid note name and `note` is what it
        /// was turned into. Such a name never overwrites a note of that name: it takes the next
        /// free one.
        renamed_from: Option<String>,
    },
    ReadNote {
        note: NoteName,
    },
    SearchNotes {
        query: String,
    },
    LoadSkill {
        skill: SkillRef,
    },
    /// `agent`'s long-term notes, read from its repository; its scratchpad is read from the folded
    /// state when it runs.
    ReadMemories {
        agent: AgentId,
    },
    /// A manager's copy of `entry` of `agent`'s scratchpad into the long-term note `note` of the
    /// same agent.
    Promote {
        agent: AgentId,
        entry: ScratchEntry,
        note: NoteName,
        prune: bool,
    },
    SearchLog {
        query: String,
        limit: usize,
    },
    /// The CEO reads the log from `from` to `to`, both in it.
    ReadLog {
        from: Seq,
        to: u64,
    },
    /// The CEO corrects one of `agent`'s notes, citing the events that show it wrong.
    Correct {
        agent: AgentId,
        note: NoteName,
        body: String,
        sources: Vec<Seq>,
    },
    /// Reflection's change, committed to main.
    Commit {
        change: x100_core::memory::MemoryChange,
    },
}

fn plan(memory: MemoryPlan) -> Plan {
    Plan {
        memory: Some(memory),
        ..Plan::default()
    }
}

/// Notes and skills are files in the project's code directory, which a project gets when it is
/// set up.
fn need_code_dir(at: &At) -> Result<(), Refusal> {
    match at.project.code_dir {
        Some(_) => Ok(()),
        None => Err(
            "memory starts when the project is set up: it is kept in the project's \
                     code directory, which the project does not have yet"
                .into(),
        ),
    }
}

fn query(text: &str) -> Result<(), Refusal> {
    if text.split_whitespace().next().is_none() {
        return Err("the query has no words".into());
    }
    Ok(())
}

pub(crate) fn remember(
    at: &At,
    note: &NoteName,
    body: &str,
    sources: &[Seq],
) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    if body.trim().is_empty() {
        return Err("the note is empty".into());
    }
    // A valid name is the note's own, and writing it again replaces it. Any other is turned into
    // one, from the name or if that leaves nothing from the body's first words, and the reply
    // says which was used.
    let (note, renamed_from) = match Memory::note_name(note) {
        Ok(valid) => (valid, None),
        Err(invalid) => {
            let first_words: String = body
                .split_whitespace()
                .take(6)
                .collect::<Vec<_>>()
                .join(" ");
            let slug = Memory::note_slug(&note.0).or_else(|| Memory::note_slug(&first_words));
            match slug {
                Some(slug) => (slug, Some(note.0.clone())),
                None => {
                    return Err(format!(
                        "{invalid}, and no name could be made from it or from the note's first \
                         words: name it with a few words of letters or digits"
                    ));
                }
            }
        }
    };
    let last = at.state.seq().map_or(0, |s| s.0);
    if let Some(bad) = sources.iter().find(|s| s.0 == 0 || s.0 > last) {
        return Err(format!(
            "event {} is not in the log, so a note cannot cite it: use the numbers `search_log` shows",
            bad.0
        ));
    }
    Ok(plan(MemoryPlan::Remember {
        note,
        body: body.to_owned(),
        sources: sources.to_vec(),
        renamed_from,
    }))
}

pub(crate) fn read_note(at: &At, note: &NoteName) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    let note = Memory::note_name(note).map_err(|e| e.to_string())?;
    Ok(plan(MemoryPlan::ReadNote { note }))
}

pub(crate) fn search_notes(at: &At, text: &str) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    query(text)?;
    Ok(plan(MemoryPlan::SearchNotes {
        query: text.to_owned(),
    }))
}

pub(crate) fn load_skill(at: &At, skill: &SkillRef) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    match skill.scope {
        SkillScope::Agent(owner) if owner != at.id() => {
            return Err(format!(
                "the skill belongs to {owner}: you load shared skills and your own"
            ));
        }
        _ => {}
    }
    Ok(plan(MemoryPlan::LoadSkill {
        skill: skill.clone(),
    }))
}

/// Whether the caller curates `agent`'s memory: a manager its direct reports', and the chief, which
/// reflects on the whole team, anyone's.
fn curates(at: &At, agent: AgentId) -> bool {
    at.is_ceo() || at.is_my_child(agent)
}

/// Whose memory the caller reads: its own, and those it curates.
fn reads_memory_of(at: &At, agent: AgentId) -> Result<(), Refusal> {
    if agent == at.id() || curates(at, agent) {
        Ok(())
    } else {
        Err(format!(
            "you read your own memory and your direct reports', and {agent} is neither"
        ))
    }
}

pub(crate) fn read_memories(at: &At, agent: AgentId) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    at.live_agent(agent)?;
    reads_memory_of(at, agent)?;
    Ok(plan(MemoryPlan::ReadMemories { agent }))
}

fn ttl(hours: Option<u32>) -> Result<Duration, Refusal> {
    let Some(hours) = hours else {
        return Ok(SCRATCH_TTL_DEFAULT);
    };
    let ttl = Duration::from_secs(u64::from(hours) * 3600);
    if hours == 0 || ttl > SCRATCH_TTL_MAX {
        return Err(format!(
            "`ttl_hours` is from 1 to {}, not {hours}",
            SCRATCH_TTL_MAX.as_secs() / 3600
        ));
    }
    Ok(ttl)
}

fn scratch_events(at: &At, events: Vec<ProjectEvent>, reply: serde_json::Value) -> Plan {
    Plan {
        events: events
            .into_iter()
            .map(|e| (Actor::Agent(at.id()), e))
            .collect(),
        reply: Some(reply.to_string()),
        ..Plan::default()
    }
}

/// What the last write dropped, as the driver is told it.
fn dropped(d: &x100_core::scratchpad::Dropped) -> serde_json::Value {
    json!({
        "expired": d.expired.iter().map(|i| i.0).collect::<Vec<_>>(),
        "evicted": d.evicted.iter().map(|i| i.0).collect::<Vec<_>>(),
    })
}

/// The scratchpad's bounds, so a driver that hit one knows them.
fn bounds() -> serde_json::Value {
    json!({
        "entries": SCRATCH_ENTRIES,
        "entry_chars": SCRATCH_ENTRY_CHARS,
        "total_chars": SCRATCH_TOTAL_CHARS,
    })
}

pub(crate) fn scratch_write(at: &At, text: &str, ttl_hours: Option<u32>) -> Result<Plan, Refusal> {
    let ttl = ttl(ttl_hours)?;
    let now = at.ctx.clock.now();
    let expires = now + ttl;
    let entry = at.me.scratchpad.next_id();
    // The same write the fold makes, on a copy, so the reply can say what made room.
    let gone = at
        .me
        .scratchpad
        .clone()
        .write(entry, text, now, Some(expires), Seq(0))
        .map_err(|e| e.to_string())?;
    Ok(scratch_events(
        at,
        vec![ProjectEvent::ScratchWritten {
            agent: at.id(),
            entry,
            text: text.to_owned(),
            expires: Some(expires),
        }],
        json!({
            "entry": entry.0,
            "expires": expires.as_millis(),
            "dropped": dropped(&gone),
            "bounds": bounds(),
        }),
    ))
}

pub(crate) fn scratch_update(
    at: &At,
    entry: ScratchId,
    text: Option<&str>,
    ttl_hours: Option<u32>,
) -> Result<Plan, Refusal> {
    if text.is_none() && ttl_hours.is_none() {
        return Err("give the new `text`, a new `ttl_hours`, or both".into());
    }
    let now = at.ctx.clock.now();
    let held = at
        .me
        .scratchpad
        .live(now)
        .find(|e| e.id == entry)
        .ok_or_else(|| {
            format!(
                "there is no entry {entry} in your scratchpad, or it has expired: write it again"
            )
        })?;
    let text = text.unwrap_or(&held.text).to_owned();
    let expires = match ttl_hours {
        Some(h) => Some(now + ttl(Some(h))?),
        None => held.expires,
    };
    let gone = at
        .me
        .scratchpad
        .clone()
        .update(entry, &text, now, expires, Seq(0))
        .map_err(|e| e.to_string())?;
    Ok(scratch_events(
        at,
        vec![ProjectEvent::ScratchUpdated {
            agent: at.id(),
            entry,
            text,
            expires,
        }],
        json!({
            "entry": entry.0,
            "expires": expires.map(Timestamp::as_millis),
            "dropped": dropped(&gone),
        }),
    ))
}

pub(crate) fn scratch_prune(
    at: &At,
    entries: &[ScratchId],
    agent: Option<AgentId>,
) -> Result<Plan, Refusal> {
    let owner = agent.unwrap_or(at.id());
    if owner != at.id() {
        at.live_agent(owner)?;
        if !curates(at, owner) {
            return Err(format!(
                "you prune your own scratchpad and your direct reports', and {owner} is not one"
            ));
        }
    }
    if entries.is_empty() {
        return Err("name the entries to prune".into());
    }
    let mut left = at
        .state
        .agent(owner)
        .map(|a| a.scratchpad.clone())
        .unwrap_or_default();
    left.prune(entries).map_err(|e| e.to_string())?;
    let now = at.ctx.clock.now();
    let mut named = entries.to_vec();
    named.sort();
    named.dedup();
    Ok(scratch_events(
        at,
        vec![ProjectEvent::ScratchPruned {
            agent: owner,
            entries: named,
        }],
        json!({ "left": left.live(now).map(|e| e.id.0).collect::<Vec<_>>() }),
    ))
}

pub(crate) fn promote(
    at: &At,
    agent: AgentId,
    entry: ScratchId,
    note: &NoteName,
    prune: bool,
) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    at.live_agent(agent)?;
    if !curates(at, agent) {
        return Err(format!(
            "you promote entries of your direct reports' scratchpads, and {agent} is not one"
        ));
    }
    let note = Memory::note_name(note).map_err(|e| e.to_string())?;
    let now = at.ctx.clock.now();
    let held = at
        .state
        .agent(agent)
        .and_then(|a| a.scratchpad.live(now).find(|e| e.id == entry))
        .ok_or_else(|| {
            format!("{agent} has no entry {entry} in its scratchpad, or it has expired")
        })?;
    Ok(plan(MemoryPlan::Promote {
        agent,
        entry: held.clone(),
        note,
        prune,
    }))
}

pub(crate) fn search_log(_at: &At, text: &str, limit: Option<u32>) -> Result<Plan, Refusal> {
    query(text)?;
    let limit = limit
        .map_or(SEARCH_DEFAULT, |l| l as usize)
        .clamp(1, SEARCH_MAX);
    Ok(plan(MemoryPlan::SearchLog {
        query: text.to_owned(),
        limit,
    }))
}
