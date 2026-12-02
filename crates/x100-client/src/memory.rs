//! An agent's memory in its two tiers, as every interface shows it: long-term notes and the
//! scratchpad, in separate sections with the same row shape, so the desktop app, the terminal
//! and the builder's MCP server draw the same two lists and say the same words.
//!
//! The daemon's `memories.list` answers with [`Memories`]; [`memory_view`] reads that into
//! sections. Nothing here reads the log or the repository.

use std::fmt::Write as _;

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::scratchpad::{SCRATCH_ENTRIES, SCRATCH_TOTAL_CHARS};
use x100_proto::Memories;

use crate::wording::{self, Names};
use crate::words::moment;

/// How many of the newest log events a client reads to build the history of an agent's memory.
pub const HISTORY_EVENTS: usize = 2_000;

/// One note or one scratchpad entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRow {
    /// The note's name, or `Entry 3`.
    pub name: String,
    /// When it was written, what it cites or when it expires.
    pub detail: String,
    pub body: String,
}

/// One tier of an agent's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySection {
    pub title: &'static str,
    /// What the tier is, in a line under its title.
    pub hint: &'static str,
    /// What to show when it has no rows.
    pub empty: &'static str,
    /// How full the tier is, if it is bounded.
    pub usage: Option<String>,
    pub rows: Vec<MemoryRow>,
    /// What happened to the tier, newest first: for the scratchpad, entries written, updated,
    /// pruned and promoted; for the long-term notes, notes written, compacted and promoted into.
    /// Empty until [`MemoryView::with_history`] fills it.
    pub history: Vec<HistoryRow>,
    /// What to show when the history has no rows.
    pub history_empty: &'static str,
}

/// One change to a tier of an agent's memory, as the Log words it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub seq: Seq,
    pub at: String,
    pub who: String,
    pub text: String,
}

/// What happened to each tier of one agent's memory, from the log's events.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemoryHistory {
    pub long_term: Vec<HistoryRow>,
    pub scratchpad: Vec<HistoryRow>,
    /// The events read did not reach back to the start of the log, so older changes are not here.
    pub partial: bool,
}

/// The history of `agent`'s two tiers from `events`, in any order, each tier newest first. A
/// promotion is in both: it leaves the scratchpad entry's agent and arrives in the note's agent.
/// A prune, by the agent or by its manager, is in the scratchpad's. Rows are worded as the Log
/// words them, so a client draws no sentence of its own. `partial` is the caller's to say, as only
/// it knows whether `events` start at the log's first.
pub fn memory_history(
    events: &[Envelope<ProjectEvent>],
    agent: AgentId,
    names: &Names,
    partial: bool,
) -> MemoryHistory {
    use ProjectEvent as P;
    let mut out = MemoryHistory {
        partial,
        ..MemoryHistory::default()
    };
    for e in events {
        let (long_term, scratchpad) = match &e.event {
            P::MemoryWritten { agent: a, .. } | P::MemoryCompacted { agent: a, .. } => {
                (*a == agent, false)
            }
            P::ScratchWritten { agent: a, .. }
            | P::ScratchUpdated { agent: a, .. }
            | P::ScratchPruned { agent: a, .. } => (false, *a == agent),
            P::ScratchPromoted {
                agent: from, into, ..
            } => (*into == agent, *from == agent),
            _ => continue,
        };
        if !long_term && !scratchpad {
            continue;
        }
        let line = wording::line(e, names);
        let row = HistoryRow {
            seq: e.seq,
            at: moment(e.at),
            who: line.who,
            text: line.text,
        };
        if long_term {
            out.long_term.push(row.clone());
        }
        if scratchpad {
            out.scratchpad.push(row);
        }
    }
    out.long_term.sort_by_key(|r| std::cmp::Reverse(r.seq));
    out.scratchpad.sort_by_key(|r| std::cmp::Reverse(r.seq));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryView {
    pub long_term: MemorySection,
    pub scratchpad: MemorySection,
    /// The history does not reach back to the start of the log.
    pub history_partial: bool,
}

impl Default for MemoryView {
    /// Both tiers with nothing in them.
    fn default() -> Self {
        memory_view(&Memories {
            notes: Vec::new(),
            scratchpad: Vec::new(),
        })
    }
}

impl MemoryView {
    /// The sections in the order every interface shows them: long-term memory, then the scratchpad.
    pub fn sections(&self) -> [&MemorySection; 2] {
        [&self.long_term, &self.scratchpad]
    }

    /// The view with each tier's history, which a client reads from the log and gives to
    /// [`memory_history`].
    pub fn with_history(mut self, h: MemoryHistory) -> MemoryView {
        self.long_term.history = h.long_term;
        self.scratchpad.history = h.scratchpad;
        self.history_partial = h.partial;
        self
    }

    /// What older history is not shown, in a line, or nothing when all of it is.
    pub fn history_note(&self) -> Option<String> {
        self.history_partial.then(|| {
            format!("History covers the newest {HISTORY_EVENTS} log events; older changes are not shown.")
        })
    }

    /// The two sections as plain text, for the terminal's command line and the builder's MCP
    /// server: each titled with its hint, its rows, then its history.
    pub fn plain(&self) -> String {
        let mut out = String::new();
        for s in self.sections() {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "## {}", s.title);
            let _ = writeln!(out, "{}", s.hint);
            if let Some(usage) = &s.usage {
                let _ = writeln!(out, "{usage}");
            }
            if s.rows.is_empty() {
                let _ = writeln!(out, "{}", s.empty);
            }
            for r in &s.rows {
                let _ = writeln!(
                    out,
                    "\n### {} ({})\n{}",
                    r.name,
                    r.detail,
                    r.body.trim_end()
                );
            }
            let _ = writeln!(out, "\nHistory");
            if s.history.is_empty() {
                let _ = writeln!(out, "{}", s.history_empty);
            }
            for h in &s.history {
                let _ = writeln!(out, "#{} {} {}: {}", h.seq.0, h.at, h.who, h.text);
            }
        }
        if let Some(note) = self.history_note() {
            let _ = writeln!(out, "\n{note}");
        }
        out
    }
}

pub fn memory_view(m: &Memories) -> MemoryView {
    let long_term = m
        .notes
        .iter()
        .map(|n| {
            let cites = if n.sources.is_empty() {
                String::new()
            } else {
                let list: Vec<String> = n.sources.iter().map(|s| format!("#{}", s.0)).collect();
                format!(", from log events {}", list.join(", "))
            };
            MemoryRow {
                name: n.name.0.clone(),
                detail: format!("written {}{cites}", moment(n.written)),
                body: n.body.clone(),
            }
        })
        .collect();
    let used: usize = m.scratchpad.iter().map(|e| e.text.chars().count()).sum();
    let scratchpad = m
        .scratchpad
        .iter()
        .map(|e| {
            let updated = if e.touched == e.written {
                String::new()
            } else {
                format!(", updated {}", moment(e.touched))
            };
            let expires = e.expires.map_or_else(
                || "never expires".to_owned(),
                |t| format!("expires {}", moment(t)),
            );
            MemoryRow {
                name: format!("Entry {}", e.id),
                detail: format!(
                    "written {}{updated}, {expires}, log event #{}",
                    moment(e.written),
                    e.source.0
                ),
                body: e.text.clone(),
            }
        })
        .collect();
    MemoryView {
        long_term: MemorySection {
            title: "Long-term memory",
            hint: "Curated notes. Reflection changes them; a manager can add to them by promoting.",
            empty: "No long-term notes yet.",
            usage: None,
            rows: long_term,
            history: Vec::new(),
            history_empty: "No changes to the long-term notes in the log.",
        },
        scratchpad: MemorySection {
            title: "Short-term scratchpad",
            hint: "Short-term entries that expire. A manager can promote one to a long-term note.",
            empty: "Nothing in the scratchpad.",
            usage: Some(format!(
                "{} of {SCRATCH_ENTRIES} entries, {used} of {SCRATCH_TOTAL_CHARS} characters",
                m.scratchpad.len()
            )),
            rows: scratchpad,
            history: Vec::new(),
            history_empty: "No changes to the scratchpad in the log.",
        },
        history_partial: false,
    }
}

#[cfg(test)]
mod tests {
    use x100_core::event::Seq;
    use x100_core::git::CommitId;
    use x100_core::memory::NoteName;
    use x100_core::scratchpad::ScratchId;
    use x100_core::time::Timestamp;
    use x100_proto::{MemoryNote, ScratchNote};

    use super::*;

    #[test]
    fn the_two_tiers_are_separate_sections_in_a_fixed_order() {
        let memories = Memories {
            notes: vec![MemoryNote {
                name: NoteName("deploys.md".into()),
                commit: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
                written: Timestamp::from_millis(1_794_387_600_000),
                sources: vec![Seq(12), Seq(40)],
                body: "Deploys go through `make ship`.".into(),
            }],
            scratchpad: vec![
                ScratchNote {
                    id: ScratchId(3),
                    text: "make ship needs the VPN".into(),
                    written: Timestamp::from_millis(1_794_387_600_000),
                    touched: Timestamp::from_millis(1_794_391_200_000),
                    expires: Some(Timestamp::from_millis(1_794_992_400_000)),
                    source: Seq(77),
                },
                ScratchNote {
                    id: ScratchId(1),
                    text: "tests live in crates/*/tests".into(),
                    written: Timestamp::from_millis(1_794_387_600_000),
                    touched: Timestamp::from_millis(1_794_387_600_000),
                    expires: None,
                    source: Seq(50),
                },
            ],
        };
        let view = memory_view(&memories);
        let titles: Vec<&str> = view.sections().iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Long-term memory", "Short-term scratchpad"]);
        assert_eq!(
            view.long_term.rows,
            [MemoryRow {
                name: "deploys.md".into(),
                detail: "written 11 Nov 09:00:00, from log events #12, #40".into(),
                body: "Deploys go through `make ship`.".into(),
            }]
        );
        assert_eq!(view.long_term.usage, None);
        assert_eq!(
            view.scratchpad.rows,
            [
                MemoryRow {
                    name: "Entry 3".into(),
                    detail: "written 11 Nov 09:00:00, updated 11 Nov 10:00:00, \
                             expires 18 Nov 09:00:00, log event #77"
                        .into(),
                    body: "make ship needs the VPN".into(),
                },
                MemoryRow {
                    name: "Entry 1".into(),
                    detail: "written 11 Nov 09:00:00, never expires, log event #50".into(),
                    body: "tests live in crates/*/tests".into(),
                },
            ]
        );
        assert_eq!(
            view.scratchpad.usage.as_deref(),
            Some("2 of 24 entries, 51 of 8000 characters")
        );
    }

    #[test]
    fn an_empty_tier_says_so_and_the_other_is_unaffected() {
        let view = memory_view(&Memories {
            notes: Vec::new(),
            scratchpad: Vec::new(),
        });
        assert!(view.long_term.rows.is_empty() && view.scratchpad.rows.is_empty());
        assert_eq!(view.long_term.empty, "No long-term notes yet.");
        assert_eq!(view.scratchpad.empty, "Nothing in the scratchpad.");
        assert_eq!(
            view.scratchpad.usage.as_deref(),
            Some("0 of 24 entries, 0 of 8000 characters")
        );
    }

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_millis(1_794_387_600_000 + secs * 1000)
    }

    #[test]
    fn promotion_and_pruning_are_in_the_history_of_the_tiers_they_touch() {
        use std::collections::HashMap;
        use x100_core::event::{Envelope, ProjectEvent as P};
        use x100_core::fold::{DaemonState, ProjectState};
        use x100_core::party::Actor;

        let f = x100_core::testing::fernleaf();
        let state = ProjectState::fold(&f.log).expect("the scenario folds");
        let daemon = DaemonState::default();
        let files = HashMap::new();
        let names = Names {
            project: &state,
            daemon: &daemon,
            files: &files,
        };
        let (worker, manager) = (f.backend, f.tech);
        let event = |seq: u64, secs: u64, by: Actor, event: P| Envelope {
            seq: Seq(seq),
            at: at(secs),
            by,
            event,
        };
        let note = NoteName("deploys.md".into());
        let commit = CommitId("0123456789abcdef0123456789abcdef01234567".into());
        let events = vec![
            event(
                30,
                1,
                Actor::Agent(worker),
                P::ScratchWritten {
                    agent: worker,
                    entry: ScratchId(1),
                    text: "make ship needs the VPN".into(),
                    expires: None,
                },
            ),
            event(
                31,
                2,
                Actor::Agent(worker),
                P::ScratchUpdated {
                    agent: worker,
                    entry: ScratchId(1),
                    text: "make ship needs the VPN on".into(),
                    expires: None,
                },
            ),
            event(
                32,
                3,
                Actor::Agent(manager),
                P::ScratchPromoted {
                    agent: worker,
                    entry: ScratchId(1),
                    source: Seq(31),
                    into: worker,
                    note: note.clone(),
                    commit: commit.clone(),
                    pruned: false,
                },
            ),
            event(
                33,
                4,
                Actor::Agent(manager),
                P::ScratchPruned {
                    agent: worker,
                    entries: vec![ScratchId(1)],
                },
            ),
            event(
                34,
                5,
                Actor::Agent(worker),
                P::MemoryWritten {
                    agent: worker,
                    note: NoteName("style.md".into()),
                    commit: commit.clone(),
                },
            ),
            // Another agent's scratchpad, promoted into the worker's notes, and an entry of the
            // worker's promoted into the manager's.
            event(
                35,
                6,
                Actor::Agent(manager),
                P::ScratchPromoted {
                    agent: manager,
                    entry: ScratchId(4),
                    source: Seq(20),
                    into: worker,
                    note: NoteName("review.md".into()),
                    commit: commit.clone(),
                    pruned: true,
                },
            ),
            event(
                36,
                7,
                Actor::Agent(manager),
                P::ScratchPromoted {
                    agent: worker,
                    entry: ScratchId(2),
                    source: Seq(25),
                    into: manager,
                    note: NoteName("ops.md".into()),
                    commit,
                    pruned: true,
                },
            ),
            // An event the history leaves out.
            event(37, 8, Actor::Builder, P::Paused),
        ];
        let history = memory_history(&events, worker, &names, true);
        let seqs = |rows: &[HistoryRow]| rows.iter().map(|r| r.seq.0).collect::<Vec<_>>();
        // Newest first, and each tier has only what touched it.
        assert_eq!(seqs(&history.scratchpad), [36, 33, 32, 31, 30]);
        assert_eq!(seqs(&history.long_term), [35, 34, 32]);
        assert!(history.partial);
        let scratch: Vec<&str> = history.scratchpad.iter().map(|r| r.text.as_str()).collect();
        assert!(
            scratch[0].contains("Promoted scratchpad entry 2") && scratch[0].contains("pruned")
        );
        assert!(
            scratch[1].starts_with("Pruned 1 scratchpad entries"),
            "{scratch:?}"
        );
        assert!(scratch[2].contains("to the memory note deploys.md"));
        let long: Vec<&str> = history.long_term.iter().map(|r| r.text.as_str()).collect();
        assert!(long[0].contains("to the memory note review.md"), "{long:?}");
        assert!(long[1].starts_with("Wrote the memory note style.md"));
        assert_eq!(history.scratchpad[3].at, "11 Nov 09:00:02");

        // Filled into the view, each section carries its own and the note says it is partial.
        let view = memory_view(&Memories {
            notes: Vec::new(),
            scratchpad: Vec::new(),
        })
        .with_history(history);
        assert_eq!(view.scratchpad.history.len(), 5);
        assert_eq!(view.long_term.history.len(), 3);
        assert!(view.history_note().is_some_and(|n| n.contains("2000")));
        let text = view.plain();
        assert!(text.find("## Long-term memory") < text.find("## Short-term scratchpad"));
        assert!(
            text.contains("#33 11 Nov 09:00:04 Tech: Pruned 1 scratchpad entries of Backend"),
            "{text}"
        );
    }
}
