//! Capacity: how much of each login's allowance is left, how much room the machine has, and how
//! work is ranked when either is short.
//!
//! A subscription login has usage windows (Claude Code's five-hour and seven-day ones, Codex's
//! primary and secondary ones). Its harness reports how full each is and when it resets, and a
//! turn that hits one ends with a limit message. Both are recorded in the daemon's log as a
//! [`UsageWindow`] per window of an [`Account`]. A harness that reports nothing has no windows,
//! and x100 learns of them only from a limit message.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::harness::{Harness, Login, ModelName};
use crate::id::HarnessId;
use crate::money::Percent;
use crate::time::Timestamp;

/// Whose allowance a usage window measures: a login that terminal drivers share, or the account a
/// headless harness runs on, which x100 knows only as that harness.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Account {
    Login(Login),
    Harness(HarnessId),
}

impl Account {
    pub fn of(harness: &Harness) -> Account {
        match &harness.login {
            Some(login) => Account::Login(login.clone()),
            None => Account::Harness(harness.id),
        }
    }
}

/// One usage window of an account, as its harness last reported it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UsageWindow {
    /// What the harness calls it, made readable: "5-hour", "7-day", or "limit" for one a limit
    /// message named in words x100 does not know.
    pub name: String,
    pub used: Percent,
    /// `None` when the harness did not say.
    pub resets_at: Option<Timestamp>,
    /// The account's models it holds back, when it covers only some: Antigravity's third-party
    /// quota spends its Claude and other non-Gemini models and leaves its Gemini models free.
    /// `None` is every model on the account, which is what every other window covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<BTreeSet<ModelName>>,
}

/// How long an account is held after a limit nothing gave a reset for, and how many such limits
/// it has had in a row since a turn last completed on it. Google's `RESOURCE_EXHAUSTED` on a
/// Gemini key says neither whether a per-minute or a daily quota ran out nor when it comes back, so
/// the hold starts short and doubles on each repeat up to the daemon's `limit_fallback`: a
/// per-minute limit costs minutes, and a spent daily quota still ends up held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Backoff {
    /// Which limit in a row this is: 1 for the first since a turn last completed on the account.
    pub count: u32,
    pub lasts: std::time::Duration,
}

impl UsageWindow {
    /// Whether it holds back `model`.
    pub fn covers(&self, model: &ModelName) -> bool {
        self.models.as_ref().is_none_or(|m| m.contains(model))
    }
}

/// A count of bytes: memory or disk.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ByteCount(pub u64);

impl ByteCount {
    pub const fn gib(n: u64) -> ByteCount {
        ByteCount(n << 30)
    }

    pub const fn mib(n: u64) -> ByteCount {
        ByteCount(n << 20)
    }
}

impl fmt::Display for ByteCount {
    /// In gigabytes with one decimal, or megabytes below one gigabyte.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gib = self.0 as f64 / f64::from(1u32 << 30);
        if gib >= 1.0 {
            write!(f, "{gib:.1} GB")
        } else {
            write!(f, "{} MB", self.0 >> 20)
        }
    }
}

/// The room on a machine, as the daemon measured it a moment ago. Never stored: it is read when a
/// driver is about to start, and when a client asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Room {
    pub memory_free: ByteCount,
    pub memory_total: ByteCount,
    /// On the fullest of the file systems that hold the daemon's data and the projects' code.
    pub disk_free: ByteCount,
    pub disk_total: ByteCount,
}

/// How a delegator marks a task's place in the queue when capacity is short. It orders the queue
/// and changes no threshold.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Background work, after everything else.
    Later,
    #[default]
    Normal,
    Urgent,
}

impl Priority {
    pub fn is_normal(&self) -> bool {
        *self == Priority::Normal
    }

    /// As agents and the builder read it: "urgent", "normal" or "later".
    pub fn name(self) -> &'static str {
        match self {
            Priority::Urgent => "urgent",
            Priority::Normal => "normal",
            Priority::Later => "later",
        }
    }
}
