use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::git::CommitId;
use crate::time::Timestamp;

pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60 * 60);
pub(crate) const DEFAULT_QUIET: Duration = Duration::from_secs(5 * 60);
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(12 * 3600);
pub(crate) const MAX_QUIET: Duration = Duration::from_secs(24 * 3600);

fn default_timeout() -> Duration {
    DEFAULT_TIMEOUT
}

fn default_quiet() -> Duration {
    DEFAULT_QUIET
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AfterMerge {
    pub command: String,
    #[serde(default)]
    pub on_host: bool,
    #[serde(default = "default_timeout")]
    pub timeout: Duration,
    #[serde(default = "default_quiet")]
    pub quiet_for: Duration,
    #[serde(default)]
    pub network: bool,
}

impl AfterMerge {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            on_host: false,
            timeout: DEFAULT_TIMEOUT,
            quiet_for: DEFAULT_QUIET,
            network: false,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("the after-merge command needs a command".into());
        }
        if self.command.contains('\0') {
            return Err("the command cannot hold a NUL character".into());
        }
        if self.timeout < Duration::from_secs(1) || self.timeout > MAX_TIMEOUT {
            return Err("its time limit must be between a second and twelve hours".into());
        }
        if self.quiet_for > MAX_QUIET {
            return Err("main can be waited on to be quiet for a day at most".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AfterMergeStart {
    pub commit: CommitId,
    pub command: String,
    pub on_host: bool,
    pub timeout: Duration,
    #[serde(default)]
    pub by_hand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterMergeOutcome {
    Passed,
    Failed { exit: Option<i32> },
    TimedOut,
    CouldNotRun { why: String },
    Lost { why: String },
}

impl AfterMergeOutcome {
    pub fn passed(&self) -> bool {
        matches!(self, AfterMergeOutcome::Passed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AfterMergeRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<(CommitId, Timestamp)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<(AfterMergeStart, Timestamp)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered: Option<CommitId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<AfterMergeEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<AfterMergeEnd>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfterMergeEnd {
    pub commit: CommitId,
    pub outcome: AfterMergeOutcome,
    pub at: Timestamp,
}

impl AfterMergeRecord {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn due(&self) -> Option<&(CommitId, Timestamp)> {
        self.due_unless(|_, _| false)
    }

    pub fn due_unless(
        &self,
        is_ancestor: impl FnOnce(&CommitId, &CommitId) -> bool,
    ) -> Option<&(CommitId, Timestamp)> {
        self.merged.as_ref().filter(|(c, _)| match &self.covered {
            None => true,
            Some(covered) if covered == c => false,
            Some(covered) => !is_ancestor(c, covered),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_checked_before_it_is_taken() {
        assert!(AfterMerge::new("make install").check().is_ok());
        assert!(AfterMerge::new("  ").check().is_err());
        assert!(AfterMerge::new("a\0b").check().is_err());
        let long = AfterMerge {
            timeout: MAX_TIMEOUT + Duration::from_secs(1),
            ..AfterMerge::new("x")
        };
        assert!(long.check().is_err());
        let quiet = AfterMerge {
            quiet_for: MAX_QUIET + Duration::from_secs(1),
            ..AfterMerge::new("x")
        };
        assert!(quiet.check().is_err());
    }

    #[test]
    fn a_setting_without_its_limits_takes_the_defaults() {
        let a: AfterMerge = serde_json::from_str(r#"{"command": "make"}"#).unwrap();
        assert_eq!(a, AfterMerge::new("make"));
    }

    #[test]
    fn a_merge_that_is_an_ancestor_of_a_covered_commit_is_not_due() {
        let older = CommitId("1111111111111111111111111111111111111111".into());
        let newer = CommitId("2222222222222222222222222222222222222222".into());
        let mut record = AfterMergeRecord {
            merged: Some((older.clone(), Timestamp::from_millis(1000))),
            ..AfterMergeRecord::default()
        };
        assert_eq!(record.due_unless(|_, _| true).map(|(c, _)| c), Some(&older));
        record.covered = Some(older.clone());
        assert_eq!(record.due_unless(|_, _| false), None);
        record.covered = Some(newer.clone());
        assert_eq!(record.due_unless(|m, c| m == &older && c == &newer), None);
        assert_eq!(
            record.due_unless(|_, _| false).map(|(c, _)| c),
            Some(&older)
        );
    }
}
