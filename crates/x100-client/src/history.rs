//! The history of a project's team as the builder reads it, newest first, the same in the app and
//! the terminal interface: each change, when, by whom, in which round, what it did and the signals
//! behind it in words, and whether it can be reverted now or why not.

use x100_core::event::Seq;
use x100_core::fold::{ChangedBy, ProjectState};
use x100_core::id::AgentId;
use x100_core::objective::RoundNo;

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLine {
    /// The event that made the change, by which it is reverted.
    pub seq: Seq,
    pub when: String,
    pub by: &'static str,
    pub round: Option<RoundNo>,
    /// What it did, step by step.
    pub what: String,
    /// What prompted it, in the chief's words. Empty for the first team and a revert.
    pub why: String,
    /// The signals it cites, each as a line.
    pub signals: Vec<String>,
    /// `Ok` when Revert would apply now, or why it would not.
    pub revert: Result<(), String>,
}

/// Who made a change, as the history says it.
pub fn by(by: ChangedBy) -> &'static str {
    match by {
        ChangedBy::Formed => "The project lead formed the team",
        ChangedBy::Approved => "The project lead, approved by you",
        ChangedBy::Chief => "The project lead, by the project's setting",
        ChangedBy::Reverted => "You reverted a change",
    }
}

pub fn lines(state: &ProjectState) -> Vec<HistoryLine> {
    let name = |a: AgentId| state.agent(a).map_or(a.to_string(), |r| r.role.clone());
    state
        .team_history()
        .iter()
        .rev()
        .map(|c| {
            let steps: Vec<String> = c.change.steps.iter().map(|s| s.words(&name)).collect();
            let mut what = steps.join(", ");
            if let Some(undone) = c.change.reverts {
                what = format!("undid #{}: {what}", undone.0);
            }
            let signals = c
                .change
                .signals
                .iter()
                .map(|q| {
                    state
                        .signals()
                        .iter()
                        .find(|g| g.seq == *q)
                        .map_or_else(|| format!("#{}", q.0), words::signal)
                })
                .collect();
            let revert = match c.reverted_by {
                Some(by) => Err(match state.last_revert(c.seq) {
                    last if last == by => {
                        format!("Reverted at #{}. Revert #{} to change it back.", by.0, by.0)
                    }
                    last => format!(
                        "Reverted at #{}, and that revert was reverted in turn. Revert #{}, the \
                         last of the chain, to change it back.",
                        by.0, last.0
                    ),
                }),
                None => state.revert(c.seq).map(drop).map_err(|e| sentence(&e.0)),
            };
            HistoryLine {
                seq: c.seq,
                when: words::moment(c.at),
                by: by(c.by),
                round: c.round,
                what,
                why: c.change.why.clone(),
                signals,
                revert,
            }
        })
        .collect()
}

/// A reason as a sentence: capitalised, ending in a full stop.
fn sentence(why: &str) -> String {
    let mut chars = why.chars();
    let first: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!("{first}{}.", chars.as_str().trim_end_matches('.'))
}
