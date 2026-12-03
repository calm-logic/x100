//! Threads: what one driver, or one subagent of it, saw and did, read a page at a time or
//! followed. A thread's rows come from two logs, the agent's transcript and the project's, and one
//! [`ThreadCursor`] is a place in both, so a page may end between two events of the project and
//! reading to the end and then following lose nothing and repeat nothing.

use serde::{Deserialize, Serialize};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::thread::{Cursor as ThreadCursor, Slice, ThreadInfo, ThreadKey};

use super::SubscriptionId;

/// The threads of a project, or of one agent or task of it. With both an agent and a task, the
/// agent's threads that acted for the task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListThreads {
    pub project: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

/// Every thread asked for, oldest first: each driver's own, and each subagent's under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadList {
    pub threads: Vec<ThreadInfo>,
}

/// A page of one thread, after a cursor. `limit` counts rows of both sources together.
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

/// Follows a thread from a cursor: the rows after it are notified first, then new ones as either
/// source gains them, each once and in the order a read gives them.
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

/// Rows of a followed thread, with the cursor to resume from after the last of them.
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
