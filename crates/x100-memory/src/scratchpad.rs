//! How the scratchpad, short-term memory kept in the log and folded into each agent's record,
//! meets the long-term notes: what a start pack shows of it, what a manager reads of it, and the
//! note a promotion writes.
//!
//! The entries and their bounds are `x100_core::scratchpad`, since the fold owns them. Nothing here
//! writes the scratchpad. A promotion writes a note, the one way an entry becomes long-term
//! memory other than reflection's own changes.

use x100_core::id::AgentId;
use x100_core::scratchpad::{ScratchEntry, Scratchpad};
use x100_core::time::Timestamp;

use crate::Memory;
use crate::error::Result;

/// The most characters of scratchpad a start pack carries, the lines and the note of what was
/// left out together. A scratchpad holds more; `read_memories` shows all of it.
pub const EXCERPT_CHARS: usize = 2_000;

/// Room kept for the line that says how many entries the excerpt left out, enough for two digits.
const OMITTED_RESERVE: usize = 70;

fn omitted(count: usize) -> String {
    format!("(+{count} older entries not shown: `read_memories` with your own id lists them all)")
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// An entry on one line: its number and its text with the whitespace between words made single.
fn line(entry: &ScratchEntry) -> String {
    let text: Vec<&str> = entry.text.split_whitespace().collect();
    format!("[{}] {}", entry.id, text.join(" "))
}

/// What a start pack shows of `pad` at `now`, within [`EXCERPT_CHARS`] characters: the entries that
/// have not expired, newest first, whole, as many as fit, and then a line counting the rest.
/// Nothing if no entry counts.
pub fn excerpt(pad: &Scratchpad, now: Timestamp) -> String {
    let lines: Vec<String> = pad.live(now).rev().map(line).collect();
    let joined = |taken: &[String]| taken.join("\n");
    if chars(&joined(&lines)) <= EXCERPT_CHARS {
        return joined(&lines);
    }
    let budget = EXCERPT_CHARS - OMITTED_RESERVE;
    let mut used = 0;
    let mut taken: Vec<String> = Vec::new();
    for l in &lines {
        let cost = chars(l) + usize::from(!taken.is_empty());
        if used + cost > budget {
            break;
        }
        used += cost;
        taken.push(l.clone());
    }
    taken.push(omitted(lines.len() - taken.len()));
    joined(&taken)
}

/// Every entry that counts at `now`, with when it was written, when it stops counting and the log
/// event that wrote it, for a manager reading a report's scratchpad. Newest first.
pub fn render(pad: &Scratchpad, now: Timestamp) -> String {
    let entries: Vec<String> = pad
        .live(now)
        .rev()
        .map(|e| {
            let expires = e
                .expires
                .map_or_else(|| "never".to_owned(), |t| t.as_millis().to_string());
            format!(
                "[{}] written at {}, expires at {expires}, log event #{}:\n{}",
                e.id,
                e.written.as_millis(),
                e.source.0,
                e.text
            )
        })
        .collect();
    entries.join("\n\n")
}

impl Memory {
    /// Copies `entry`, which sits in `owner`'s scratchpad, into the long-term note `name` of
    /// `into`, by `by`, citing the log event that wrote the entry. Returns the name it was kept
    /// under and the commit, like `remember`.
    pub fn promote(
        &self,
        owner: AgentId,
        entry: &ScratchEntry,
        into: AgentId,
        name: &x100_core::memory::NoteName,
        by: AgentId,
        at: Timestamp,
    ) -> Result<(x100_core::memory::NoteName, x100_core::git::CommitId)> {
        let body = format!(
            "{}\n\nPromoted by {by} from scratchpad entry {} of {owner}, written by log event #{}.",
            entry.text.trim_end(),
            entry.id,
            entry.source.0
        );
        self.remember(into, name, &body, &[entry.source], at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::event::Seq;
    use x100_core::scratchpad::ScratchId;

    fn t(ms: u64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    fn pad(texts: &[&str]) -> Scratchpad {
        let mut pad = Scratchpad::default();
        for (i, text) in texts.iter().enumerate() {
            let at = i as u64 + 1;
            pad.write(pad.next_id(), text, t(at), None, Seq(at))
                .unwrap();
        }
        pad
    }

    #[test]
    fn the_excerpt_is_newest_first_one_line_each() {
        let pad = pad(&["first fact", "second\n  fact"]);
        assert_eq!(excerpt(&pad, t(10)), "[2] second fact\n[1] first fact");
    }

    #[test]
    fn an_empty_scratchpad_has_no_excerpt() {
        assert_eq!(excerpt(&Scratchpad::default(), t(1)), "");
    }

    #[test]
    fn the_excerpt_trims_at_its_budget_to_the_character() {
        // Two entries whose lines are `[1] ` and `[2] ` plus text, joined by one newline, so
        // 991 + 1000 characters of text fill the budget exactly.
        let newest = 1000;
        let oldest = EXCERPT_CHARS - 2 * 4 - 1 - newest;
        assert_eq!(oldest, 991);
        let at_budget = pad(&[&"a".repeat(oldest), &"b".repeat(newest)]);
        let shown = excerpt(&at_budget, t(10));
        assert_eq!(shown.chars().count(), EXCERPT_CHARS);
        assert_eq!(
            shown,
            format!("[2] {}\n[1] {}", "b".repeat(newest), "a".repeat(oldest))
        );

        // One more character and the older entry no longer fits whole: it is left out, and the
        // line that says so is inside the budget too.
        let over = pad(&[&"a".repeat(oldest + 1), &"b".repeat(newest)]);
        let shown = excerpt(&over, t(10));
        assert_eq!(
            shown,
            format!(
                "[2] {}\n(+1 older entries not shown: `read_memories` with your own id lists them all)",
                "b".repeat(newest)
            )
        );
        assert!(shown.chars().count() <= EXCERPT_CHARS);
    }

    #[test]
    fn a_trimmed_excerpt_with_its_note_stays_within_the_budget() {
        let texts: Vec<String> = (0..24).map(|i| format!("{i:0>990}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        // Twenty-four entries of 990 characters do not all stay in a scratchpad (8000 total),
        // but the excerpt must still hold when a pad is as full as it can be.
        let pad = pad(&refs);
        let shown = excerpt(&pad, t(100));
        assert!(shown.chars().count() <= EXCERPT_CHARS, "{}", shown.len());
        assert!(shown.ends_with("lists them all)"));
        assert!(shown.starts_with(&format!("[{}] ", pad.entries().last().unwrap().id)));
    }

    #[test]
    fn expired_entries_are_not_in_the_excerpt_or_the_read() {
        let mut pad = Scratchpad::default();
        pad.write(ScratchId(1), "gone soon", t(1), Some(t(100)), Seq(1))
            .unwrap();
        pad.write(ScratchId(2), "stays", t(2), None, Seq(2))
            .unwrap();
        assert_eq!(excerpt(&pad, t(99)), "[2] stays\n[1] gone soon");
        assert_eq!(excerpt(&pad, t(100)), "[2] stays");
        assert_eq!(
            render(&pad, t(100)),
            "[2] written at 2, expires at never, log event #2:\nstays"
        );
    }
}
