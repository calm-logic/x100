use x100_core::event::Seq;
use x100_core::fold::{ChangedBy, ProjectState};
use x100_core::id::AgentId;
use x100_core::objective::RoundNo;

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLine {
    pub seq: Seq,
    pub when: String,
    pub by: &'static str,
    pub round: Option<RoundNo>,
    pub what: String,
    pub why: String,
    pub signals: Vec<String>,
    pub revert: Result<(), String>,
}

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

fn sentence(why: &str) -> String {
    let mut chars = why.chars();
    let first: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!("{first}{}.", chars.as_str().trim_end_matches('.'))
}
