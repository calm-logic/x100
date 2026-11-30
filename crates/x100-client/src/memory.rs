//! An agent's memory in its two tiers, as every interface shows it: long-term notes and the
//! scratchpad, in separate sections with the same row shape, so the desktop app, the terminal
//! and the builder's MCP server draw the same two lists and say the same words.
//!
//! The daemon's `memories.list` answers with [`Memories`]; [`memory_view`] reads that into
//! sections. Nothing here reads the log or the repository.

use x100_core::scratchpad::{SCRATCH_ENTRIES, SCRATCH_TOTAL_CHARS};
use x100_proto::Memories;

use crate::words::moment;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryView {
    pub long_term: MemorySection,
    pub scratchpad: MemorySection,
}

impl MemoryView {
    /// The sections in the order every interface shows them: long-term memory, then the scratchpad.
    pub fn sections(&self) -> [&MemorySection; 2] {
        [&self.long_term, &self.scratchpad]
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
        },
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
}
