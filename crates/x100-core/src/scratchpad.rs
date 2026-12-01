//! The worker scratchpad: short-term memory, kept apart from the curated long-term notes.
//!
//! Every agent has one. It is a short, rolling list of entries (a discovery, a gotcha, a map of
//! files and symbols, a build or test quirk, the context of a task) that its next driver and its
//! manager can read. It is folded from events, so it is recorded in the project's log, survives a
//! driver handoff and a daemon restart, and needs no repository. Expiry and eviction run on the
//! time the events carry, which is the project's clock, so the fake clock drives them in tests.
//!
//! The long-term notes (`memory`) are git files that reflection curates. Nothing here is a note
//! until a manager promotes an entry.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::time::Timestamp;

/// The most entries a scratchpad holds. A write past it drops the entry untouched longest.
pub const SCRATCH_ENTRIES: usize = 24;
/// The longest entry, in characters. Longer is two entries, or a note.
pub const SCRATCH_ENTRY_CHARS: usize = 1_000;
/// The most characters all of a scratchpad's entries hold together. A write past it drops the
/// entries untouched longest until it fits.
pub const SCRATCH_TOTAL_CHARS: usize = 8_000;
/// How long an entry lasts when its writer sets no time: a week, so it spans a long task and a
/// few handoffs and is gone once the work it served is.
pub const SCRATCH_TTL_DEFAULT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The longest an entry may be set to last.
pub const SCRATCH_TTL_MAX: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// An entry's number in its agent's scratchpad, counting from 1. Never reused, so a number a
/// manager read is still the same entry, or none, when it promotes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScratchId(pub u32);

impl std::fmt::Display for ScratchId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScratchEntry {
    pub id: ScratchId,
    pub text: String,
    /// When the entry was first written.
    pub written: Timestamp,
    /// When it was last written or updated: what orders eviction, oldest first.
    pub touched: Timestamp,
    /// When it stops counting, or `None` for never.
    pub expires: Option<Timestamp>,
    /// The log event that last wrote it, so a promoted note can cite it.
    pub source: Seq,
}

impl ScratchEntry {
    /// Whether the entry no longer counts at `now`.
    pub fn expired(&self, now: Timestamp) -> bool {
        self.expires.is_some_and(|e| e <= now)
    }
}

/// One agent's scratchpad: its entries, the one touched longest ago first, and the number the
/// next entry gets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scratchpad {
    entries: Vec<ScratchEntry>,
    next: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScratchError {
    #[error("the entry is empty")]
    Empty,
    #[error(
        "the entry is {chars} characters, over the {SCRATCH_ENTRY_CHARS} an entry may hold: \
         write two entries, or `remember` a note for what should last"
    )]
    TooLong { chars: usize },
    #[error("there is no entry {0} in the scratchpad")]
    NoSuchEntry(ScratchId),
    #[error("the next entry is {expected}, not {got}")]
    WrongId { expected: ScratchId, got: ScratchId },
}

/// What a write took out to make room.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dropped {
    /// Entries whose time had passed.
    pub expired: Vec<ScratchId>,
    /// Entries touched longest ago, dropped to fit the bounds.
    pub evicted: Vec<ScratchId>,
}

impl Dropped {
    pub fn is_empty(&self) -> bool {
        self.expired.is_empty() && self.evicted.is_empty()
    }
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn check(text: &str) -> Result<(), ScratchError> {
    if text.trim().is_empty() {
        return Err(ScratchError::Empty);
    }
    match chars(text) {
        n if n > SCRATCH_ENTRY_CHARS => Err(ScratchError::TooLong { chars: n }),
        _ => Ok(()),
    }
}

impl Scratchpad {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry still held, expired ones too, the one touched longest ago first.
    pub fn entries(&self) -> &[ScratchEntry] {
        &self.entries
    }

    /// The entries that count at `now`, the one touched longest ago first.
    pub fn live(&self, now: Timestamp) -> impl DoubleEndedIterator<Item = &ScratchEntry> {
        self.entries.iter().filter(move |e| !e.expired(now))
    }

    pub fn entry(&self, id: ScratchId) -> Option<&ScratchEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The number the next entry gets.
    pub fn next_id(&self) -> ScratchId {
        ScratchId(self.next + 1)
    }

    /// The characters the entries hold together.
    pub fn total_chars(&self) -> usize {
        self.entries.iter().map(|e| chars(&e.text)).sum()
    }

    /// Adds entry `id`, which must be [`Self::next_id`], at `at`. Entries whose time has passed go
    /// first, then those touched longest ago until the bounds hold. Returns what went.
    pub fn write(
        &mut self,
        id: ScratchId,
        text: &str,
        at: Timestamp,
        expires: Option<Timestamp>,
        source: Seq,
    ) -> Result<Dropped, ScratchError> {
        check(text)?;
        if id != self.next_id() {
            return Err(ScratchError::WrongId {
                expected: self.next_id(),
                got: id,
            });
        }
        self.next = id.0;
        self.entries.push(ScratchEntry {
            id,
            text: text.to_owned(),
            written: at,
            touched: at,
            expires,
            source,
        });
        Ok(self.make_room(at, id))
    }

    /// Replaces entry `id`'s text and time and makes it the newest.
    pub fn update(
        &mut self,
        id: ScratchId,
        text: &str,
        at: Timestamp,
        expires: Option<Timestamp>,
        source: Seq,
    ) -> Result<Dropped, ScratchError> {
        check(text)?;
        let at_index = self
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or(ScratchError::NoSuchEntry(id))?;
        let mut entry = self.entries.remove(at_index);
        entry.text = text.to_owned();
        entry.touched = at;
        entry.expires = expires;
        entry.source = source;
        self.entries.push(entry);
        Ok(self.make_room(at, id))
    }

    /// Takes out the entries named. All must exist, or none are taken out.
    pub fn prune(&mut self, ids: &[ScratchId]) -> Result<(), ScratchError> {
        if let Some(missing) = ids.iter().find(|i| self.entry(**i).is_none()) {
            return Err(ScratchError::NoSuchEntry(*missing));
        }
        self.entries.retain(|e| !ids.contains(&e.id));
        Ok(())
    }

    /// Drops what has expired at `at`, then the entries touched longest ago until the entry count
    /// and the characters fit, never `keep`, the one just written.
    fn make_room(&mut self, at: Timestamp, keep: ScratchId) -> Dropped {
        let mut dropped = Dropped::default();
        self.entries.retain(|e| {
            let gone = e.id != keep && e.expired(at);
            if gone {
                dropped.expired.push(e.id);
            }
            !gone
        });
        while self.entries.len() > SCRATCH_ENTRIES || self.total_chars() > SCRATCH_TOTAL_CHARS {
            let Some(oldest) = self.entries.iter().position(|e| e.id != keep) else {
                break;
            };
            dropped.evicted.push(self.entries.remove(oldest).id);
        }
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ms: u64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    fn add(pad: &mut Scratchpad, text: &str, at: u64) -> Dropped {
        let id = pad.next_id();
        pad.write(id, text, t(at), None, Seq(at)).unwrap()
    }

    #[test]
    fn ids_count_from_one_and_are_not_reused() {
        let mut pad = Scratchpad::default();
        add(&mut pad, "a", 1);
        add(&mut pad, "b", 2);
        pad.prune(&[ScratchId(2)]).unwrap();
        add(&mut pad, "c", 3);
        let ids: Vec<u32> = pad.entries().iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [1, 3]);
    }

    #[test]
    fn a_write_with_another_id_is_refused() {
        let mut pad = Scratchpad::default();
        let err = pad
            .write(ScratchId(5), "a", t(1), None, Seq(1))
            .unwrap_err();
        assert_eq!(
            err,
            ScratchError::WrongId {
                expected: ScratchId(1),
                got: ScratchId(5)
            }
        );
    }

    #[test]
    fn an_entry_is_bounded_in_characters_not_bytes() {
        let mut pad = Scratchpad::default();
        let fits = "é".repeat(SCRATCH_ENTRY_CHARS);
        assert!(
            pad.write(ScratchId(1), &fits, t(1), None, Seq(1)).is_ok(),
            "{SCRATCH_ENTRY_CHARS} two-byte characters are within the limit"
        );
        let over = "é".repeat(SCRATCH_ENTRY_CHARS + 1);
        assert_eq!(
            pad.write(ScratchId(2), &over, t(2), None, Seq(2)),
            Err(ScratchError::TooLong {
                chars: SCRATCH_ENTRY_CHARS + 1
            })
        );
        assert_eq!(
            pad.write(ScratchId(2), "  \n", t(2), None, Seq(2)),
            Err(ScratchError::Empty)
        );
    }

    #[test]
    fn the_twenty_fifth_entry_drops_the_one_touched_longest_ago() {
        let mut pad = Scratchpad::default();
        for i in 1..=SCRATCH_ENTRIES as u64 {
            assert!(add(&mut pad, "x", i).is_empty());
        }
        // Touching the first entry makes it the newest, so the second goes.
        pad.update(ScratchId(1), "x again", t(100), None, Seq(100))
            .unwrap();
        let dropped = add(&mut pad, "y", 101);
        assert_eq!(dropped.evicted, [ScratchId(2)]);
        assert_eq!(pad.entries().len(), SCRATCH_ENTRIES);
        assert!(pad.entry(ScratchId(1)).is_some());
    }

    #[test]
    fn the_total_drops_entries_until_it_fits_and_keeps_the_new_one() {
        let mut pad = Scratchpad::default();
        let big = "z".repeat(SCRATCH_ENTRY_CHARS);
        for i in 1..=8u64 {
            assert!(add(&mut pad, &big, i).is_empty());
        }
        assert_eq!(pad.total_chars(), SCRATCH_TOTAL_CHARS);
        let dropped = add(&mut pad, "one more", 9);
        assert_eq!(dropped.evicted, [ScratchId(1)]);
        assert_eq!(
            pad.total_chars(),
            7 * SCRATCH_ENTRY_CHARS + "one more".len()
        );
    }

    #[test]
    fn a_write_drops_the_entries_whose_time_has_passed_and_keeps_the_rest() {
        let mut pad = Scratchpad::default();
        pad.write(ScratchId(1), "short", t(0), Some(t(10)), Seq(1))
            .unwrap();
        pad.write(ScratchId(2), "never", t(1), None, Seq(2))
            .unwrap();
        pad.write(ScratchId(3), "later", t(2), Some(t(50)), Seq(3))
            .unwrap();
        // Before its time an entry counts; at it, it does not.
        assert_eq!(pad.live(t(9)).count(), 3);
        assert_eq!(pad.live(t(10)).count(), 2);
        let dropped = pad.write(ScratchId(4), "now", t(20), None, Seq(4)).unwrap();
        assert_eq!(dropped.expired, [ScratchId(1)]);
        let ids: Vec<u32> = pad.entries().iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [2, 3, 4]);
    }

    #[test]
    fn an_update_replaces_text_and_time_and_moves_the_entry_last() {
        let mut pad = Scratchpad::default();
        add(&mut pad, "first", 1);
        add(&mut pad, "second", 2);
        pad.update(ScratchId(1), "first, revised", t(5), Some(t(99)), Seq(5))
            .unwrap();
        let first = &pad.entries()[1];
        assert_eq!(first.id, ScratchId(1));
        assert_eq!(first.text, "first, revised");
        assert_eq!(first.written, t(1));
        assert_eq!(first.touched, t(5));
        assert_eq!(first.expires, Some(t(99)));
        assert_eq!(first.source, Seq(5));
        assert_eq!(
            pad.update(ScratchId(9), "x", t(6), None, Seq(6)),
            Err(ScratchError::NoSuchEntry(ScratchId(9)))
        );
    }

    #[test]
    fn a_prune_naming_a_missing_entry_takes_nothing_out() {
        let mut pad = Scratchpad::default();
        add(&mut pad, "a", 1);
        assert_eq!(
            pad.prune(&[ScratchId(1), ScratchId(7)]),
            Err(ScratchError::NoSuchEntry(ScratchId(7)))
        );
        assert_eq!(pad.entries().len(), 1);
    }
}
