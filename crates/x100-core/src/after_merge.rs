//! The project's after-merge command: what the builder has run once work lands on main, such as a
//! fresh local build, a preview or a deploy. The builder's alone to set, and no agent can set it,
//! change it or start it.
//!
//! It runs on main as x100's merges leave it, once main has been quiet for a while, one run at a
//! time: merges that land while one runs, or within `quiet_for` of each other, are covered by one
//! run of the newest. A run is recorded when it starts and when it ends, so a log shows one start
//! and one end for each, whatever restarts of the daemon fall between.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::git::CommitId;
use crate::time::Timestamp;

/// The limit a run gets unless the builder sets another: room for a release build.
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How long main must be quiet after a merge before a run starts, unless the builder sets another.
pub(crate) const DEFAULT_QUIET: Duration = Duration::from_secs(5 * 60);
/// The longest a run may be given.
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(12 * 3600);
/// The longest main may be waited on to be quiet.
pub(crate) const MAX_QUIET: Duration = Duration::from_secs(24 * 3600);

fn default_timeout() -> Duration {
    DEFAULT_TIMEOUT
}

fn default_quiet() -> Duration {
    DEFAULT_QUIET
}

/// The command run after a merge into main: `/bin/sh -c` in the project's code folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AfterMerge {
    pub command: String,
    /// Run on the builder's machine as the builder, with no sandbox, started apart from the daemon
    /// so it outlives a restart of it. Off, it runs in a sandbox of its own on a copy of main, as
    /// the check command does. Turned on only through a switch that asks first.
    #[serde(default)]
    pub on_host: bool,
    /// How long it may run before it is stopped, with everything it started.
    #[serde(default = "default_timeout")]
    pub timeout: Duration,
    /// How long main must go without a merge before a run starts.
    #[serde(default = "default_quiet")]
    pub quiet_for: Duration,
    /// Whether a sandboxed run has the network. A run on the host has the machine's.
    #[serde(default)]
    pub network: bool,
}

impl AfterMerge {
    /// The setting for `command`, with every other part at its default.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            on_host: false,
            timeout: DEFAULT_TIMEOUT,
            quiet_for: DEFAULT_QUIET,
            network: false,
        }
    }

    /// Why the builder's setting cannot be used, in words for the builder. Checked where it comes
    /// in; the log holds only settings that passed.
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

/// A run's start. `commit` is the main it runs for, given to it as `X100_COMMIT`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AfterMergeStart {
    pub commit: CommitId,
    /// The command as it was set when the run started.
    pub command: String,
    pub on_host: bool,
    pub timeout: Duration,
    /// The builder started it by hand, rather than a merge.
    #[serde(default)]
    pub by_hand: bool,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterMergeOutcome {
    /// It exited 0.
    Passed,
    /// It exited with another code, or was ended by a signal (`None`).
    Failed { exit: Option<i32> },
    /// It ran past its limit and was stopped, with everything it started.
    TimedOut,
    /// It could not be started.
    CouldNotRun { why: String },
    /// Nothing is known of how it ended: a sandboxed run the daemon stopped in the middle of, or a
    /// run on the host that left no exit status. Main is run again.
    Lost { why: String },
}

impl AfterMergeOutcome {
    pub fn passed(&self) -> bool {
        matches!(self, AfterMergeOutcome::Passed)
    }
}

/// The after-merge command's state, folded from the log.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AfterMergeRecord {
    /// The newest commit x100 merged into main, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<(CommitId, Timestamp)>,
    /// The run under way, and when it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<(AfterMergeStart, Timestamp)>,
    /// The main the last run that counts was of: the one under way, or the last that ended other
    /// than lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered: Option<CommitId>,
    /// The last run that ended, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<AfterMergeEnd>,
    /// The last run, when it did not pass: it waits for the builder until a run passes or the
    /// command is cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<AfterMergeEnd>,
}

/// A run that ended.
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

    /// The main a run is owed for, and when it was merged: x100 merged it and no run that counts
    /// was of it.
    pub fn due(&self) -> Option<&(CommitId, Timestamp)> {
        self.merged
            .as_ref()
            .filter(|(c, _)| self.covered.as_ref() != Some(c))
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
}
