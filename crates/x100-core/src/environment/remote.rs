use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::Risk;
use crate::environment::EnvironmentPurpose;
use crate::id::{ActionId, AgentId, EnvironmentId, MachineId, ProjectId, TaskId};
use crate::machine::Reach;
use crate::process::ProcessName;
use crate::run::Lease;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteInput {
    pub environment: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<ProcessName>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteOperation {
    pub project: ProjectId,
    pub actor: AgentId,
    pub task: TaskId,
    pub lease: Lease,
    pub environment: EnvironmentId,
    pub environment_name: String,
    pub purpose: EnvironmentPurpose,
    pub workdir: String,
    pub machine: MachineId,
    pub machine_name: String,
    pub reach: Reach,
    pub risk_floor: Risk,
    pub directory: String,
    pub command: String,
    pub limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<ProcessName>,
}

impl RemoteOperation {
    pub const FOREGROUND_DEFAULT: u32 = 10 * 60;
    pub const FOREGROUND_LONGEST: u32 = 2 * 60 * 60;
    pub const BACKGROUND_LONGEST: u32 = 24 * 60 * 60;

    pub fn is_background(&self) -> bool {
        self.name.is_some()
    }

    pub fn limit(&self) -> Duration {
        Duration::from_secs(self.limit.into())
    }

    pub fn place(&self) -> String {
        format!("{}:{}", self.machine_name, shown_directory(&self.directory))
    }

    pub fn item_id(action: ActionId) -> String {
        format!("remote:{action}")
    }
}

pub fn shown_directory(directory: &str) -> String {
    match directory {
        "." => "~".into(),
        path if path.starts_with('/') => path.into(),
        path => format!("~/{path}"),
    }
}

pub fn directory_within(workdir: &str, asked: Option<&str>) -> String {
    let Some(asked) = asked else {
        return workdir.to_owned();
    };
    match asked {
        "~" | "~/" => ".".into(),
        path if path.starts_with('/') => path.into(),
        path if path.starts_with("~/") => path["~/".len()..].into(),
        path if workdir == "." => path.into(),
        path => format!("{}/{path}", workdir.trim_end_matches('/')),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteOutcome {
    Exited { code: u8 },
    TimedOut,
    Stopped { why: String },
    LinkDropped,
    Unwatched,
    NotRun { why: String },
    Unknown { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteStream {
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteOutput {
    pub stdout: RemoteStream,
    pub stderr: RemoteStream,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteResult {
    pub outcome: RemoteOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub survivors: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<RemoteOutput>,
}

impl RemoteResult {
    pub fn not_run(why: impl Into<String>) -> Self {
        Self {
            outcome: RemoteOutcome::NotRun { why: why.into() },
            survivors: Some(0),
            output: None,
        }
    }

    pub fn exit_code(&self) -> Option<u8> {
        match self.outcome {
            RemoteOutcome::Exited { code } => Some(code),
            _ => None,
        }
    }

    pub fn ran_to_its_end(&self) -> bool {
        self.exit_code().is_some() && self.survivors == Some(0) && self.output.is_some()
    }

    pub fn succeeded(&self) -> bool {
        self.ran_to_its_end() && self.exit_code() == Some(0)
    }

    pub fn error(&self) -> Option<String> {
        (!self.ran_to_its_end()).then(|| self.words())
    }

    pub fn words(&self) -> String {
        let outcome = match &self.outcome {
            RemoteOutcome::Exited { code } => format!("exit code {code}"),
            RemoteOutcome::TimedOut => "ran past its time limit and was ended".into(),
            RemoteOutcome::Stopped { why } => format!("stopped: {why}"),
            RemoteOutcome::LinkDropped => "the connection was lost and it was ended there".into(),
            RemoteOutcome::Unwatched => "one of x100's processes beside it was killed, so it was \
                 ended and its exit code is not known"
                .into(),
            RemoteOutcome::NotRun { why } => return format!("did not run: {why}"),
            RemoteOutcome::Unknown { why } => return format!("how it ended is not known: {why}"),
        };
        let unseen = match self.output {
            Some(_) => "",
            None => ". Output after x100 lost contact was not seen",
        };
        let left = match self.survivors {
            Some(0) => String::new(),
            Some(n) => format!(". Processes it started that still run there: {n}"),
            None => ". Some of the processes it started may still run there".into(),
        };
        format!("{outcome}{unseen}{left}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_starts_at_the_granted_one_unless_it_names_its_own_start() {
        for (workdir, asked, directory, shown) in [
            (".", None, ".", "~"),
            ("work", None, "work", "~/work"),
            (".", Some("app"), "app", "~/app"),
            ("work", Some("app"), "work/app", "~/work/app"),
            ("/srv/", Some("app"), "/srv/app", "/srv/app"),
            ("work", Some("~/other"), "other", "~/other"),
            ("work", Some("~"), ".", "~"),
            ("work", Some("/tmp"), "/tmp", "/tmp"),
        ] {
            let found = directory_within(workdir, asked);
            assert_eq!(found, directory, "{workdir} {asked:?}");
            assert_eq!(shown_directory(&found), shown);
        }
    }

    #[test]
    fn only_an_exit_code_with_nothing_left_behind_and_all_output_seen_is_a_clean_end() {
        let stream = RemoteStream {
            bytes: 0,
            sha256: String::new(),
        };
        let clean = RemoteResult {
            outcome: RemoteOutcome::Exited { code: 0 },
            survivors: Some(0),
            output: Some(RemoteOutput {
                stdout: stream.clone(),
                stderr: stream,
            }),
        };
        assert!(clean.succeeded());
        assert_eq!(clean.error(), None);
        let with = |change: fn(&mut RemoteResult)| {
            let mut result = clean.clone();
            change(&mut result);
            result
        };
        for doubtful in [
            with(|r| r.survivors = None),
            with(|r| r.survivors = Some(2)),
            with(|r| r.output = None),
            with(|r| r.outcome = RemoteOutcome::LinkDropped),
            with(|r| r.outcome = RemoteOutcome::Unwatched),
            with(|r| r.outcome = RemoteOutcome::Unknown { why: "gone".into() }),
        ] {
            assert!(!doubtful.succeeded(), "{doubtful:?}");
            assert!(doubtful.error().is_some(), "{doubtful:?}");
        }
        let failed = with(|r| r.outcome = RemoteOutcome::Exited { code: 3 });
        assert!(failed.ran_to_its_end() && !failed.succeeded());
    }
}
