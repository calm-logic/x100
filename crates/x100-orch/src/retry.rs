//! Blocked harnesses tried again by the daemon, with no one asking.
//!
//! A blocked harness is kept out of every project, but one driver at a time may start on it when
//! its try is due ([`x100_router::Occupancy::allow_trial`]). The first turn on it that completes
//! unblocks it, and the agents waiting for it start. A try that ends without one makes the next
//! wait longer: [`FIRST`] after the block, then twice as long each time, up to [`CAP`]. A change
//! to the harness's login files, as signing in again makes, brings the next try forward to now.
//!
//! The schedule lives only in the running daemon. The log records the block, the builder being
//! told of a refused key that outlasted [`x100_core::harness::KEY_REFUSED_LIMIT`], and the
//! unblock: one line per change of state, none per try. A daemon started again takes the blocks
//! from its log and tries each from its start.

use std::collections::BTreeMap;
use std::time::Duration;

use x100_core::id::{DriverId, HarnessId};
use x100_core::time::Timestamp;

use crate::sandbox::LoginFiles;

/// The wait before the first try. A refused login is most often one a driver saw just before
/// another process refreshed it, which a driver started a moment later gets past.
pub(crate) const FIRST: Duration = Duration::from_secs(10);

/// The longest wait between tries. A failed try starts a driver that is refused before the model
/// runs, so it costs no tokens; five minutes keeps those few, and a login mended outside x100 is
/// found within five minutes even when its files did not change where the daemon looks.
pub(crate) const CAP: Duration = Duration::from_secs(5 * 60);

/// The wait after `failed` tries that ended without a completed turn.
pub(crate) fn backoff(failed: u32) -> Duration {
    FIRST
        .checked_mul(1u32.checked_shl(failed).unwrap_or(u32::MAX))
        .map_or(CAP, |d| d.min(CAP))
}

/// One blocked harness's tries.
#[derive(Debug, Clone)]
struct Retry {
    /// When the block it tries began: a new block of the same harness starts its tries afresh.
    since: Timestamp,
    /// Tries that ended without a completed turn.
    failed: u32,
    /// When the next try may start.
    due: Timestamp,
    /// The driver trying it now.
    trying: Option<DriverId>,
    /// Every project's loop was told the try is due, so it is not told again each tick.
    woken: bool,
    /// The harness's login files as they were at the last try, if it runs on a login.
    login: Option<LoginFiles>,
}

/// Every blocked harness's tries, kept by the fleet so a try is taken under the same lock as the
/// room the driver takes.
#[derive(Debug, Default)]
pub(crate) struct Schedule {
    harnesses: BTreeMap<HarnessId, Retry>,
}

/// A blocked harness as the log has it, and its login files as they are now.
pub(crate) struct Block {
    pub harness: HarnessId,
    pub since: Timestamp,
    pub login: Option<LoginFiles>,
}

impl Schedule {
    /// Brings the schedule in line with the blocks in the log at `now`, and says whether a try
    /// became due that the loops have not been told of. A new block is first tried [`FIRST`]
    /// after it began; a block no longer in the log is forgotten; a harness whose login files
    /// changed since its last try is tried now.
    pub fn tick(&mut self, blocks: Vec<Block>, now: Timestamp) -> bool {
        let mut kept = BTreeMap::new();
        for b in blocks {
            let retry = match self.harnesses.remove(&b.harness) {
                Some(mut r) if r.since == b.since => {
                    if r.trying.is_none()
                        && let (Some(was), Some(is)) = (&r.login, &b.login)
                        && was != is
                    {
                        r.due = r.due.min(now);
                        r.woken = false;
                    }
                    r.login = b.login;
                    r
                }
                _ => Retry {
                    since: b.since,
                    failed: 0,
                    due: b.since + FIRST,
                    trying: None,
                    woken: false,
                    login: b.login,
                },
            };
            kept.insert(b.harness, retry);
        }
        self.harnesses = kept;
        let mut wake = false;
        for r in self.harnesses.values_mut() {
            if r.trying.is_none() && r.due <= now && !r.woken {
                r.woken = true;
                wake = true;
            }
        }
        wake
    }

    /// The blocked harnesses a driver may start on at `now` to try them.
    pub fn due(&self, now: Timestamp) -> impl Iterator<Item = HarnessId> + '_ {
        self.harnesses
            .iter()
            .filter(move |(_, r)| r.trying.is_none() && r.due <= now)
            .map(|(h, _)| *h)
    }

    /// `driver` started on `harness`: if its try was due, the driver is the try, and no other
    /// starts on it until the driver ends.
    pub fn started(&mut self, harness: HarnessId, driver: DriverId, now: Timestamp) {
        if let Some(r) = self.harnesses.get_mut(&harness)
            && r.trying.is_none()
            && r.due <= now
        {
            r.trying = Some(driver);
        }
    }

    /// `driver` ended. If it was a try and its harness is still blocked, no turn of it
    /// completed, so the next try waits longer.
    pub fn ended(&mut self, driver: DriverId, now: Timestamp) {
        for r in self.harnesses.values_mut() {
            if r.trying == Some(driver) {
                r.trying = None;
                r.failed = r.failed.saturating_add(1);
                r.due = now + backoff(r.failed);
                r.woken = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_millis(1_000_000 + secs * 1000)
    }

    fn block(harness: HarnessId, since: Timestamp) -> Block {
        Block {
            harness,
            since,
            login: None,
        }
    }

    #[test]
    fn the_wait_doubles_from_ten_seconds_to_five_minutes() {
        let waits: Vec<u64> = (0..8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(backoff(u32::MAX), CAP);
    }

    /// One driver tries a due harness; while it runs no other may; a try that ends without a
    /// completed turn makes the next wait twice as long.
    #[test]
    fn one_driver_at_a_time_tries_a_due_harness_and_each_failed_try_waits_longer() {
        let h = HarnessId::from_u128(1);
        let mut s = Schedule::default();
        assert!(!s.tick(vec![block(h, at(0))], at(0)));
        assert_eq!(s.due(at(9)).count(), 0, "not before the first wait");
        assert!(
            s.tick(vec![block(h, at(0))], at(10)),
            "the loops are woken once"
        );
        assert!(!s.tick(vec![block(h, at(0))], at(11)), "and not again");
        assert_eq!(s.due(at(10)).collect::<Vec<_>>(), [h]);

        let first = DriverId::from_u128(1);
        s.started(h, first, at(10));
        assert_eq!(s.due(at(12)).count(), 0, "one try at a time");
        s.ended(first, at(15));
        assert_eq!(s.due(at(34)).count(), 0);
        assert_eq!(s.due(at(35)).collect::<Vec<_>>(), [h], "twenty seconds on");

        let second = DriverId::from_u128(2);
        s.started(h, second, at(35));
        s.ended(second, at(35));
        assert_eq!(s.due(at(74)).count(), 0);
        assert_eq!(s.due(at(75)).collect::<Vec<_>>(), [h], "forty seconds on");
    }

    /// A driver that starts on a harness whose try is not due is no try, and a block that left
    /// the log is forgotten; the same harness blocked again starts its tries afresh.
    #[test]
    fn a_new_block_is_tried_afresh_and_an_ended_one_is_forgotten() {
        let h = HarnessId::from_u128(1);
        let mut s = Schedule::default();
        s.tick(vec![block(h, at(0))], at(10));
        s.started(h, DriverId::from_u128(1), at(10));
        s.ended(DriverId::from_u128(1), at(10));
        s.tick(vec![], at(11));
        assert_eq!(s.due(at(1000)).count(), 0, "unblocked");
        s.tick(vec![block(h, at(500))], at(500));
        assert_eq!(s.due(at(509)).count(), 0);
        assert_eq!(s.due(at(510)).collect::<Vec<_>>(), [h], "ten seconds after");
        s.started(h, DriverId::from_u128(2), at(505));
        assert_eq!(
            s.due(at(510)).count(),
            1,
            "a start before it was due is no try"
        );
    }

    /// Signing in again changes the login files, and the next try is now rather than after the
    /// wait.
    #[test]
    fn a_change_to_the_login_files_brings_the_next_try_forward() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".credentials.json");
        std::fs::write(&file, "old").unwrap();
        let files = |dir: &std::path::Path| LoginFiles::of(dir, &[".credentials.json"]);
        let h = HarnessId::from_u128(1);
        let mut s = Schedule::default();
        let with_login = |s: &mut Schedule, now| {
            s.tick(
                vec![Block {
                    harness: h,
                    since: at(0),
                    login: Some(files(dir.path())),
                }],
                now,
            )
        };
        with_login(&mut s, at(10));
        s.started(h, DriverId::from_u128(1), at(10));
        s.ended(DriverId::from_u128(1), at(12));
        with_login(&mut s, at(13));
        assert_eq!(s.due(at(13)).count(), 0, "waiting twenty seconds");
        // A new file renamed over the old, as a sign-in writes it.
        let new = dir.path().join("new");
        std::fs::write(&new, "new").unwrap();
        std::fs::rename(&new, &file).unwrap();
        assert!(
            with_login(&mut s, at(14)),
            "due now, and the loops are woken"
        );
        assert_eq!(s.due(at(14)).collect::<Vec<_>>(), [h]);
    }
}
