use serde::{Deserialize, Serialize};

use crate::id::{AgentId, RunId, TaskId};
use crate::run::RunPurpose;
use crate::task_search::TaskStatus;
use crate::thread::{Capture, ThreadState};
use crate::time::Timestamp;

pub use crate::thread::ThreadKind;

pub const DEFAULT_BYTE_BUDGET: u32 = 32_768;
pub const MAX_BYTE_BUDGET: u32 = 262_144;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Message,
    Thinking,
    Tool,
    Subagent,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reference {
    pub thread_kind: ThreadKind,
    pub thread: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub agent: Option<AgentId>,
    pub task: Option<TaskId>,
    pub run: Option<RunId>,
    pub turn: Option<u32>,
    pub position: u64,
    pub author: String,
    pub time: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Continuation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_position: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(default)]
    pub text_offset: usize,
    #[serde(default)]
    pub skip: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_kind: Option<ThreadKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<BlockKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_state: Option<TaskStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub around: Option<Reference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_budget: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continuation: Option<Continuation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    pub reference: Reference,
    pub kind: BlockKind,
    pub quote: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    pub task_state: Option<TaskStatus>,
    pub landed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_state: Option<ThreadState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_active: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_run: Option<ChildRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildRun {
    pub run: RunId,
    pub agent: AgentId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continues: Option<RunId>,
    pub session: SessionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_refused: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Live,
    Resumable,
    Gone,
}

impl SessionState {
    pub fn of(
        state: &crate::fold::ProjectState,
        run: &crate::fold::RunRecord,
        now: crate::time::Timestamp,
    ) -> SessionState {
        use crate::run::{EndReason, LeaseState, NextTask, RetireReason};
        let Some(lease) = run.latest().and_then(|l| state.lease(l)) else {
            return SessionState::Gone;
        };
        if lease.state.is_live() {
            return SessionState::Live;
        }
        let kept = matches!(
            lease.state,
            LeaseState::Ended(EndReason::Retired(
                RetireReason::AssignmentEnded
                    | RetireReason::WaitsOnTheBuilder
                    | RetireReason::SlotNeeded
                    | RetireReason::SandboxChanged
                    | RetireReason::NextTask(NextTask::Kept)
            ))
        );
        let in_window = state
            .warm_until(lease.lease)
            .is_some_and(|until| now < until);
        let held = state.continued_by(run.run.id).is_none();
        match kept && lease.session.is_some() && in_window && held {
            true => SessionState::Resumable,
            false => SessionState::Gone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundRun {
    pub run: RunId,
    pub thread: String,
    pub agent: AgentId,
    pub purpose: RunPurpose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub state: ThreadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Timestamp>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub passages: Vec<Passage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<Continuation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<BoundRun>,
}
