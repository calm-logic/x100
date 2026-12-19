use serde::{Deserialize, Serialize};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::thread::{Pos, Slice, ThreadAddress, ThreadInfo, ThreadItem};

use super::SubscriptionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadToolUsage {
    pub project: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListThreads {
    pub project: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRuns {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunList {
    pub runs: Vec<x100_core::fold::RunRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenNeeds {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedList {
    pub needs: Vec<ThreadItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadList {
    pub threads: Vec<ThreadInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThread {
    pub project: ProjectId,
    pub thread: ThreadAddress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Pos>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadPage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ThreadInfo>,
    pub slice: Slice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeThread {
    pub project: ProjectId,
    pub thread: ThreadAddress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Pos>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refresh: Vec<Pos>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSubscribed {
    pub subscription: SubscriptionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ThreadInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refreshed: Vec<ThreadItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadNotice {
    pub subscription: SubscriptionId,
    pub rows: Vec<ThreadItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Pos>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchThreads {
    pub project: ProjectId,
    pub filter: Box<x100_core::thread_search::Query>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMatches {
    pub passages: Vec<x100_core::thread_search::Passage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<x100_core::thread_search::Continuation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<x100_core::thread_search::BoundRun>,
}
