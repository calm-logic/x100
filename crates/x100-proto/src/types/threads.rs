use serde::{Deserialize, Serialize};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::thread::{Cursor as ThreadCursor, Slice, ThreadInfo, ThreadKey};

use super::SubscriptionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListThreads {
    pub project: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadList {
    pub threads: Vec<ThreadInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThread {
    pub project: ProjectId,
    pub thread: ThreadKey,
    #[serde(default)]
    pub after: ThreadCursor,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadPage {
    pub info: ThreadInfo,
    pub slice: Slice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeThread {
    pub project: ProjectId,
    pub thread: ThreadKey,
    #[serde(default)]
    pub after: ThreadCursor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSubscribed {
    pub subscription: SubscriptionId,
    pub info: ThreadInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadNotice {
    pub subscription: SubscriptionId,
    pub rows: Vec<x100_core::thread::Row>,
    pub cursor: ThreadCursor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchThreads {
    pub project: ProjectId,
    pub filter: x100_core::thread_search::Query,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMatches {
    pub passages: Vec<x100_core::thread_search::Passage>,
}
