use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use x100_core::id::ActionId;

use crate::marks::Kept;
use crate::unreachable::Unreachable;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error(
        "an operation id is 1 to 64 letters, digits, `_` and `-`, starting with a letter or a digit"
    )]
    OperationId,
    #[error("a command cannot be empty or hold a NUL character")]
    Command,
    #[error("a command is at most {} bytes", Command::LONGEST)]
    CommandTooLong,
    #[error(
        "a directory cannot be empty, hold a NUL character or be longer than {} bytes",
        Directory::LONGEST
    )]
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperationId(String);

impl OperationId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for OperationId {
    type Err = TextError;

    fn from_str(text: &str) -> Result<Self, TextError> {
        let plain = text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        if plain && text.len() <= 64 && text.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            Ok(Self(text.to_owned()))
        } else {
            Err(TextError::OperationId)
        }
    }
}

impl From<ActionId> for OperationId {
    fn from(action: ActionId) -> Self {
        Self(action.to_string())
    }
}

impl fmt::Display for OperationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command(String);

impl Command {
    pub const LONGEST: usize = 100 * 1024;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Command {
    type Err = TextError;

    fn from_str(text: &str) -> Result<Self, TextError> {
        if text.is_empty() || text.contains('\0') {
            return Err(TextError::Command);
        }
        if text.len() > Self::LONGEST {
            return Err(TextError::CommandTooLong);
        }
        Ok(Self(text.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory(String);

impl Directory {
    pub const LONGEST: usize = 4096;

    pub fn home() -> Self {
        Self(".".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Directory {
    type Err = TextError;

    fn from_str(text: &str) -> Result<Self, TextError> {
        if text.is_empty() || text.contains('\0') || text.len() > Self::LONGEST {
            return Err(TextError::Directory);
        }
        Ok(Self(text.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub operation: OperationId,
    pub command: Command,
    pub directory: Directory,
    pub limit: Duration,
    pub keep: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Exited(u8),
    TimedOut,
    Stopped,
    LinkDropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub stdout: Kept,
    pub stderr: Kept,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotRun {
    #[error(transparent)]
    Unreachable(#[from] Unreachable),
    #[error("the directory is not there, or it cannot be entered")]
    NoDirectory,
    #[error("this operation was started before, and a run is never started twice")]
    AlreadyStarted,
    #[error("the folder ~/.x100-remote cannot be written there")]
    NoRecord,
    #[error(
        "the machine has neither `perl` nor `setsid`, or no `ps`, so the command could not be ended later"
    )]
    NoGroup,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("the command did not run: {0}")]
    NotRun(#[from] NotRun),
    #[error("the link was lost, so how the command ended is not known yet: {said}")]
    Lost { said: String, output: Output },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Over(Outcome),
    NotRun(NotRun),
    Running,
    Unknown,
}

impl Found {
    pub(crate) fn from_word(word: &str) -> Found {
        if let Some(code) = word.strip_prefix("exit ").and_then(|n| n.parse().ok()) {
            return Found::Over(Outcome::Exited(code));
        }
        match word {
            "timeout" => Found::Over(Outcome::TimedOut),
            "stopped" => Found::Over(Outcome::Stopped),
            "link" => Found::Over(Outcome::LinkDropped),
            "running" => Found::Running,
            "no-directory" => Found::NotRun(NotRun::NoDirectory),
            "already-started" => Found::NotRun(NotRun::AlreadyStarted),
            "no-record" => Found::NotRun(NotRun::NoRecord),
            "no-group" => Found::NotRun(NotRun::NoGroup),
            _ => Found::Unknown,
        }
    }
}
