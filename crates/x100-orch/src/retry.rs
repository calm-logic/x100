use std::collections::BTreeMap;
use std::time::Duration;

use x100_core::id::HarnessId;
use x100_core::run::Lease;
use x100_core::time::Timestamp;

use crate::sandbox::LoginFiles;

pub(crate) const FIRST: Duration = Duration::from_secs(10);

pub(crate) const CAP: Duration = Duration::from_secs(5 * 60);

pub(crate) fn backoff(failed: u32) -> Duration {
    FIRST
        .checked_mul(1u32.checked_shl(failed).unwrap_or(u32::MAX))
        .map_or(CAP, |d| d.min(CAP))
}

#[derive(Debug, Clone)]
struct Retry {
    since: Timestamp,
    failed: u32,
    due: Timestamp,
    trying: Option<Lease>,
    woken: bool,
    login: Option<LoginFiles>,
    floor: Duration,
}

#[derive(Debug, Default)]
pub(crate) struct Schedule {
    harnesses: BTreeMap<HarnessId, Retry>,
}

pub(crate) struct Block {
    pub harness: HarnessId,
    pub since: Timestamp,
    pub login: Option<LoginFiles>,
    pub floor: Duration,
}

impl Schedule {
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
                    r.floor = b.floor;
                    r
                }
                _ => Retry {
                    since: b.since,
                    failed: 0,
                    due: b.since + FIRST.max(b.floor),
                    trying: None,
                    woken: false,
                    login: b.login,
                    floor: b.floor,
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

    pub fn due(&self, now: Timestamp) -> impl Iterator<Item = HarnessId> + '_ {
        self.harnesses
            .iter()
            .filter(move |(_, r)| r.trying.is_none() && r.due <= now)
            .map(|(h, _)| *h)
    }

    pub fn started(&mut self, harness: HarnessId, lease: Lease, now: Timestamp) {
        if let Some(r) = self.harnesses.get_mut(&harness)
            && r.trying.is_none()
            && r.due <= now
        {
            r.trying = Some(lease);
        }
    }

    pub fn ended(&mut self, lease: Lease, now: Timestamp) {
        for r in self.harnesses.values_mut() {
            if r.trying == Some(lease) {
                r.trying = None;
                r.failed = r.failed.saturating_add(1);
                r.due = now + backoff(r.failed).max(r.floor);
                r.woken = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::id::RunId;

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_millis(1_000_000 + secs * 1000)
    }

    fn block(harness: HarnessId, since: Timestamp) -> Block {
        Block {
            harness,
            since,
            login: None,
            floor: Duration::ZERO,
        }
    }

    #[test]
    fn the_wait_doubles_from_ten_seconds_to_five_minutes() {
        let waits: Vec<u64> = (0..8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(backoff(u32::MAX), CAP);
    }

    #[test]
    fn one_connection_at_a_time_tries_a_due_harness_and_each_failed_try_waits_longer() {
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

        let first = Lease::first(RunId::from_u128(1));
        s.started(h, first, at(10));
        assert_eq!(s.due(at(12)).count(), 0, "one try at a time");
        s.ended(first, at(15));
        assert_eq!(s.due(at(34)).count(), 0);
        assert_eq!(s.due(at(35)).collect::<Vec<_>>(), [h], "twenty seconds on");

        let second = Lease::first(RunId::from_u128(2));
        s.started(h, second, at(35));
        s.ended(second, at(35));
        assert_eq!(s.due(at(74)).count(), 0);
        assert_eq!(s.due(at(75)).collect::<Vec<_>>(), [h], "forty seconds on");
    }

    #[test]
    fn a_block_with_a_floor_is_tried_no_sooner_than_it_each_time() {
        let h = HarnessId::from_u128(1);
        let hour = Duration::from_secs(3600);
        let paid = Block {
            floor: hour,
            ..block(h, at(0))
        };
        let mut s = Schedule::default();
        s.tick(vec![paid], at(10));
        assert_eq!(s.due(at(3599)).count(), 0, "not within the hour");
        assert_eq!(s.due(at(3600)).collect::<Vec<_>>(), [h]);
        let first = Lease::first(RunId::from_u128(1));
        s.started(h, first, at(3600));
        s.ended(first, at(3601));
        assert_eq!(
            s.due(at(7200)).count(),
            0,
            "a failed try waits the hour again"
        );
        assert_eq!(s.due(at(7201)).collect::<Vec<_>>(), [h]);
    }

    #[test]
    fn a_new_block_is_tried_afresh_and_an_ended_one_is_forgotten() {
        let h = HarnessId::from_u128(1);
        let mut s = Schedule::default();
        s.tick(vec![block(h, at(0))], at(10));
        s.started(h, Lease::first(RunId::from_u128(1)), at(10));
        s.ended(Lease::first(RunId::from_u128(1)), at(10));
        s.tick(vec![], at(11));
        assert_eq!(s.due(at(1000)).count(), 0, "unblocked");
        s.tick(vec![block(h, at(500))], at(500));
        assert_eq!(s.due(at(509)).count(), 0);
        assert_eq!(s.due(at(510)).collect::<Vec<_>>(), [h], "ten seconds after");
        s.started(h, Lease::first(RunId::from_u128(2)), at(505));
        assert_eq!(
            s.due(at(510)).count(),
            1,
            "a start before it was due is no try"
        );
    }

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
                    floor: Duration::ZERO,
                }],
                now,
            )
        };
        with_login(&mut s, at(10));
        s.started(h, Lease::first(RunId::from_u128(1)), at(10));
        s.ended(Lease::first(RunId::from_u128(1)), at(12));
        with_login(&mut s, at(13));
        assert_eq!(s.due(at(13)).count(), 0, "waiting twenty seconds");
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
