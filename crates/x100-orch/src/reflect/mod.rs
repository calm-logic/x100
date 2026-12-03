//! Reflection: when it starts ([`start`]), what it is given ([`given`]), and the file and log work
//! of its calls that need no lab: reading the log, correcting a note, and committing a change
//! straight to main when the project does not trial changes. Each call returns the events it
//! caused and what the chief reads. Everything in the repositories goes through `x100-memory`.

mod given;
mod start;

pub(crate) use start::{at_score, reflect, schedule_job, scheduled, started};

use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::memory::NoteName;
use x100_core::time::Timestamp;
use x100_core::trial::TrialChange;
use x100_memory::{Memory, Target};
use x100_store::ProjectStore;

use crate::recall::{Done, readable};
use crate::tools::{READ_LOG_MAX, who};

/// How much of an event without words of its own `read_log` shows, in characters.
const RECORD_CHARS: usize = 600;

/// Events `from` to `to` of the log, one line each, at most [`READ_LOG_MAX`].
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

fn failed(e: x100_memory::Error) -> String {
    e.to_string()
}

/// Rewrites a note the log shows to be wrong, as one commit on main. It is never put on trial.
pub(crate) fn correct(
    memory: &Memory,
    agent: AgentId,
    note: &NoteName,
    body: &str,
    sources: &[Seq],
    now: Timestamp,
) -> Result<Done, String> {
    let old = memory.note(agent, note).map_err(|e| match e {
        x100_memory::Error::NotFound(_) => format!(
            "{agent} has no note {}: a correction rewrites a note that is there",
            note.0
        ),
        other => failed(other),
    })?;
    let (name, commit) = memory
        .remember(agent, &old.name, body, sources, now)
        .map_err(failed)?;
    let reply = serde_json::json!({ "corrected": name, "commit": commit.0 }).to_string();
    Ok(Done {
        events: vec![ProjectEvent::MemoryWritten {
            agent,
            note: name,
            commit,
        }],
        reply,
    })
}

/// Commits reflection's change straight to main: a skill as one commit, a compaction as one
/// commit once it is found to leave the memory smaller with an index that lists every note.
pub(crate) fn commit(
    memory: &Memory,
    change: &TrialChange,
    now: Timestamp,
) -> Result<Done, String> {
    match change {
        TrialChange::EditSkill { skill, body } | TrialChange::NewSkill { skill, body } => {
            let new = matches!(change, TrialChange::NewSkill { .. });
            skill_exists(memory, skill, new)?;
            let message = format!("skill {}: reflection's change", skill.name.0);
            let (version, commit) = memory
                .write_skill(skill, body, &Target::Main, &message)
                .map_err(failed)?
                .ok_or_else(|| format!("{} already says that", skill.name.0))?;
            let reply = serde_json::json!({
                "committed": skill.name.0, "version": version.0, "commit": commit.0
            })
            .to_string();
            Ok(Done {
                events: vec![ProjectEvent::SkillCommitted {
                    skill: skill.clone(),
                    version,
                    commit,
                    trial: None,
                }],
                reply,
            })
        }
        TrialChange::CompactMemory { agent, notes } => {
            let changes = memory.compaction(*agent, notes).map_err(failed)?;
            let branch = format!("reflection/compact-{}", now.as_millis());
            let target = Target::Branch(branch.clone());
            let message = "reflection's compaction";
            memory
                .change_notes(*agent, &target, &changes, now, message)
                .map_err(failed)?;
            let sizes = (
                memory.size_on(*agent, &Target::Main).map_err(failed)?,
                memory.size_on(*agent, &target).map_err(failed)?,
            );
            if let Err(why) = check_compaction(sizes.0, sizes.1) {
                memory
                    .discard(x100_core::memory::SkillScope::Agent(*agent), &branch)
                    .map_err(failed)?;
                return Err(why);
            }
            let commit = memory.merge_notes(*agent, &branch, now).map_err(failed)?;
            let reply = serde_json::json!({
                "compacted": agent, "bytes_before": sizes.0.bytes,
                "bytes_after": sizes.1.bytes, "commit": commit.0
            })
            .to_string();
            Ok(Done {
                events: vec![ProjectEvent::MemoryCompacted {
                    agent: *agent,
                    commit,
                    trial: None,
                }],
                reply,
            })
        }
    }
}

/// An edit needs the skill on main, and a new skill needs its name free.
pub(crate) fn skill_exists(
    memory: &Memory,
    skill: &x100_core::memory::SkillRef,
    new: bool,
) -> Result<(), String> {
    match (memory.skill(skill, &Target::Main), new) {
        (Ok(_), false) | (Err(x100_memory::Error::NotFound(_)), true) => Ok(()),
        (Ok(_), true) => Err(format!(
            "there is a skill {} already: propose an edit of it",
            skill.name.0
        )),
        (Err(x100_memory::Error::NotFound(_)), false) => Err(format!(
            "there is no skill {} to edit: propose it as a new skill",
            skill.name.0
        )),
        (Err(e), _) => Err(failed(e)),
    }
}

fn check_compaction(before: x100_memory::Size, after: x100_memory::Size) -> Result<(), String> {
    if after.bytes >= before.bytes {
        return Err(format!(
            "the compaction leaves the memory at {} bytes, and it was {}: a compaction must \
             make it smaller",
            after.bytes, before.bytes
        ));
    }
    if after.unlisted > 0 {
        return Err(format!(
            "after the compaction the index is over its limit: {} notes would not be listed",
            after.unlisted
        ));
    }
    Ok(())
}

#[test]
fn a_compaction_must_make_the_memory_smaller_and_fit_its_index() {
    let size = |bytes, unlisted| x100_memory::Size {
        bytes,
        unlisted,
        notes: 4,
    };
    assert!(check_compaction(size(1000, 3), size(600, 0)).is_ok());
    assert!(check_compaction(size(1000, 0), size(1000, 0)).is_err());
    assert!(check_compaction(size(1000, 0), size(1200, 0)).is_err());
    let over = check_compaction(size(9000, 10), size(8000, 2)).unwrap_err();
    assert!(over.contains("over its limit"), "{over}");
}
