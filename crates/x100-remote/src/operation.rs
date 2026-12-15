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
    #[error("a time limit is at most {} hours", Limit::LONGEST.as_secs() / 3600)]
    Limit,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit(Duration);

impl Limit {
    pub const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);

    pub fn duration(self) -> Duration {
        self.0
    }
}

impl TryFrom<Duration> for Limit {
    type Error = TextError;

    fn try_from(duration: Duration) -> Result<Self, TextError> {
        if duration > Self::LONGEST {
            return Err(TextError::Limit);
        }
        Ok(Self(duration))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub operation: OperationId,
    pub command: Command,
    pub directory: Directory,
    pub limit: Limit,
    pub keep: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Outcome {
    #[error("the command ended with exit code {0}")]
    Exited(u8),
    #[error("the command ran past its time limit and was ended")]
    TimedOut,
    #[error("the command was stopped")]
    Stopped,
    #[error("the connection was lost and the command was ended")]
    LinkDropped,
    #[error(
        "one of x100's own processes beside the command was killed, so the command was ended and its exit code is not \
         known"
    )]
    Unwatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Survivors {
    Counted(u32),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ending {
    pub outcome: Outcome,
    pub survivors: Survivors,
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.outcome.fmt(f)?;
        match self.survivors {
            Survivors::Counted(0) => Ok(()),
            Survivors::Unknown => f.write_str(
                ", but the processes it started could not all be checked there, so some may still run",
            ),
            Survivors::Counted(left) => write!(
                f,
                ", but processes it started could not be ended and still run there: {left}"
            ),
        }
    }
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
    #[error("it was ended before it had started, so it can no longer start")]
    EndedFirst,
    #[error("the folder ~/.x100-remote cannot be written there")]
    NoRecord,
    #[error(
        "the machine has neither `perl` nor `setsid`, or its `ps` does not work, so the command could not be ended later"
    )]
    NoGroup,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("the command did not run: {0}")]
    NotRun(#[from] NotRun),
    #[error(
        "this operation was started before and is never started twice, so look up how that run ended"
    )]
    AlreadyStarted,
    #[error(
        "the machine's list of processes could not be read, so nothing was started now, and whether an earlier start of \
         this operation still runs there is not known"
    )]
    Unchecked,
    #[error("the link was lost, so how the command ended is not known yet: {said}")]
    Lost { said: String, output: Output },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Found {
    #[error("{0}")]
    Over(Ending),
    #[error("the command did not run: {0}")]
    NotRun(NotRun),
    #[error("the command still runs")]
    Running,
    #[error("the machine has no record of this operation, and it can no longer start there")]
    Barred,
    #[error(
        "the machine has no record of how this operation ended: it may have run, it may still be on its way, or its \
         record is gone"
    )]
    Unknown,
}

impl Found {
    pub(crate) fn from_word(word: &str) -> Found {
        match word {
            "running" => Found::Running,
            "barred" => Found::Barred,
            "no-directory" => Found::NotRun(NotRun::NoDirectory),
            "no-record" => Found::NotRun(NotRun::NoRecord),
            "no-group" => Found::NotRun(NotRun::NoGroup),
            _ => Ending::from_word(word).map_or(Found::Unknown, Found::Over),
        }
    }
}

impl Ending {
    fn from_word(word: &str) -> Option<Ending> {
        let (survivors, why) = word.strip_prefix("over ")?.split_once(' ')?;
        let outcome = match why {
            "timeout" => Outcome::TimedOut,
            "stopped" => Outcome::Stopped,
            "link" => Outcome::LinkDropped,
            "unwatched" => Outcome::Unwatched,
            _ => Outcome::Exited(why.strip_prefix("exit ")?.parse().ok()?),
        };
        Some(Ending {
            outcome,
            survivors: match survivors {
                "unknown" => Survivors::Unknown,
                count => Survivors::Counted(count.parse().ok()?),
            },
        })
    }
}
