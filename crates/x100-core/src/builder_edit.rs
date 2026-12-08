use crate::capacity::Priority;
use crate::id::TaskId;
use crate::spec::SpecLink;
use crate::size::Size;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonAssignment {
    Unassigned,
    Builder,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct IssueFields {
    pub title: Option<String>,
    pub ask: Option<String>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<TaskId>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub milestone: Option<Option<String>>,
    pub assignee: Option<PersonAssignment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewIssue {
    pub request_id: String,
    pub title: String,
    #[serde(default)]
    pub ask: String,
    pub parent: Option<TaskId>,
    pub priority: Option<Priority>,
    pub size: Option<Size>,
    #[serde(default)]
    pub specs: Vec<SpecLink>,
    pub milestone: Option<String>,
    pub assignee: Option<PersonAssignment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditedTask {
    pub task: TaskId,
    pub number: usize,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseState {
    Cancel,
    Discard,
    Reopen,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateIssue {
    pub task: TaskId,
    pub if_revision: Option<u64>,
    pub title: Option<String>,
    pub ask: Option<String>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<TaskId>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub milestone: Option<Option<String>>,
    pub assignee: Option<PersonAssignment>,
    pub priority: Option<Priority>,
    pub size: Option<Size>,
    pub specs: Option<Vec<SpecLink>>,
    pub state: Option<CloseState>,
    pub reason: Option<String>,
    pub survivor: Option<TaskId>,
    pub sha: Option<crate::git::CommitId>,
    pub note: Option<String>,
}

fn nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(d).map(Some)
}
