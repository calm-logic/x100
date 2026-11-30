//! Local observations of an offered model. Reading them performs no provider I/O.

use std::time::Duration;

use x100_core::capacity::Account;
use x100_core::fold::{BlockedRecord, DaemonState, WindowRecord};
use x100_core::harness::{CoolOff, HarnessModel, ModelName};
use x100_core::id::HarnessId;
use x100_core::money::Percent;
use x100_core::time::Timestamp;

use crate::{Installed, REHEAR};

/// The provider's most limiting recent reading for this model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Headroom {
    Unknown,
    Stale,
    Observed(Percent),
}

pub struct Availability<'a> {
    pub installed: bool,
    pub missing_credential: bool,
    pub blocked: Option<&'a BlockedRecord>,
    pub cooling: Option<&'a CoolOff>,
    pub account: Option<Account>,
    windows: &'a [WindowRecord],
    model: &'a ModelName,
    pub now: Timestamp,
    pub fallback: Duration,
}

pub fn availability<'a>(
    daemon: &'a DaemonState,
    installed: &Installed,
    harness: HarnessId,
    model: &'a ModelName,
    now: Timestamp,
) -> Availability<'a> {
    let account = daemon.harness(harness).map(Account::of);
    let windows = account.as_ref().map_or(&[][..], |a| daemon.windows(a));
    let cooling = daemon
        .cooling_off(&HarnessModel {
            harness,
            model: model.clone(),
        })
        .map(|r| &r.cool_off)
        .filter(|c| c.until > now);
    Availability {
        installed: installed.harnesses.contains(&harness),
        missing_credential: daemon
            .harness(harness)
            .and_then(|h| h.credential)
            .is_some_and(|key| daemon.credentials().all(|r| r.credential.reference != key)),
        blocked: daemon.is_blocked(harness),
        cooling,
        account,
        windows,
        model,
        now,
        fallback: daemon.settings().limit_fallback,
    }
}

impl Availability<'_> {
    pub fn windows(&self) -> impl Iterator<Item = &WindowRecord> {
        self.windows.iter().filter(|w| w.window.covers(self.model))
    }

    /// A new observation may be due while a known quota still holds until its reset.
    pub fn fresh(&self, window: &WindowRecord) -> bool {
        !window.reset
            && self.now.since(window.heard) < REHEAR
            && window.clears_at(self.fallback) > self.now
    }

    pub fn headroom(&self) -> Headroom {
        let mut fullest = None;
        for window in self.windows() {
            if !self.fresh(window) {
                return Headroom::Stale;
            }
            fullest = fullest.max(Some(window.window.used));
        }
        match fullest {
            Some(used) => {
                Headroom::Observed(Percent::new(100 - used.value()).expect("percentage complement"))
            }
            None => Headroom::Unknown,
        }
    }

    pub fn limiting_window(&self, stops_at: Percent) -> Option<&WindowRecord> {
        self.windows()
            .filter(|w| w.used_at(self.now, self.fallback) >= stops_at)
            .max_by_key(|w| w.clears_at(self.fallback))
    }
}
