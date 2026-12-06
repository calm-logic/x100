use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::harness::{Harness, Login, ModelName};
use crate::id::HarnessId;
use crate::money::Percent;
use crate::time::Timestamp;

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UsageWindow {
    pub name: String,
    pub used: Percent,
    pub resets_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<BTreeSet<ModelName>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Backoff {
    pub count: u32,
    pub lasts: std::time::Duration,
}

impl UsageWindow {
    pub fn covers(&self, model: &ModelName) -> bool {
        self.models.as_ref().is_none_or(|m| m.contains(model))
    }
}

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
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gib = self.0 as f64 / f64::from(1u32 << 30);
        if gib >= 1.0 {
            write!(f, "{gib:.1} GB")
        } else {
            write!(f, "{} MB", self.0 >> 20)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Room {
    pub memory_free: ByteCount,
    pub memory_total: ByteCount,
    pub disk_free: ByteCount,
    pub disk_total: ByteCount,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Later,
    #[default]
    Normal,
    Urgent,
}

impl Priority {
    pub fn is_normal(&self) -> bool {
        *self == Priority::Normal
    }

    pub fn name(self) -> &'static str {
        match self {
            Priority::Urgent => "urgent",
            Priority::Normal => "normal",
            Priority::Later => "later",
        }
    }
}
