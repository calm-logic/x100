//! The contract every other x100 crate builds on: ids, domain types, the events, the seven state
//! machines, the folds of both logs into what each tab shows, and the `Clock` trait with a fake
//! clock for tests. No I/O and no async runtime.
//!
//! The seven machines are pure functions `next(&State, &Event) -> Result<State, Rejected>`:
//! [`agent::next`], [`driver::next`], [`job::next`], [`action::next`], [`task::next`],
//! [`trial::next`] and [`objective::next`] for a round.

pub mod access;
pub mod action;
pub mod after_merge;
pub mod agent;
pub mod appearance;
pub mod builder_edit;
pub mod bytes;
pub mod capacity;
pub mod codebase;
pub mod comment;
pub mod control;
pub mod credential;
pub mod decision;
pub mod dice;
pub mod driver;
pub mod effort;
pub mod environment;
pub mod event;
pub mod evidence;
pub mod file;
pub mod fold;
pub mod git;
pub mod harness;
pub mod id;
pub mod inbox;
pub mod integration;
pub mod job;
pub mod ledger;
pub mod machine;
pub mod memory;
pub mod message;
pub mod money;
pub mod objective;
pub mod party;
pub mod process;
pub mod project;
pub mod rating;
pub mod review;
pub mod sandbox;
pub mod scratchpad;
pub mod settings;
pub mod signal;
pub mod size;
pub mod spec;
pub mod stuck;
pub mod task;
pub mod task_history;
pub mod task_search;
pub mod team;
pub mod terminal;
#[cfg(feature = "testing")]
pub mod testing;
pub mod thread;
pub mod time;
pub mod tool;
pub mod transcript;
pub mod trial;
pub mod wait;

#[cfg(test)]
mod verify;

pub use machine::{MachineKind, Rejected};
pub use time::{Clock, FakeClock, Timestamp};

/// Domain terminology aliases: a `Worker` is the durable org-chart seat (stored on the wire under
/// `agent` for stored-log compatibility).
pub mod worker {
    pub use crate::agent::{
        Agent as Worker, AgentEvent as WorkerEvent, AgentState as WorkerState, Position, Waiting,
        next,
    };
    pub use crate::fold::AgentRecord as WorkerRecord;
    pub use crate::id::WorkerId;
}

/// Domain terminology aliases: an `AgentRun` is a swappable coding-agent harness/model instance
/// driving a worker inside a sandbox (stored on the wire under `driver` for stored-log
/// compatibility).
pub mod agent_run {
    pub use crate::driver::{
        ContextFill, Driver as AgentRun, DriverEvent as AgentRunEvent,
        DriverState as AgentRunState, DriverWait, EndReason, FAILURES_BEFORE_HOLDING, Failure,
        Handoff, HandoffCause, InFlight, Incompatible, PlannedReason, Purpose, RetireReason,
        StartReason, StopReason, TakeoverCause, Unfit, View, next,
    };
    pub use crate::fold::DriverRecord as AgentRunRecord;
    pub use crate::id::AgentRunId;
}
