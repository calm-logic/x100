//! An agent's transcript: what its drivers said and did, in x100's own format so no provider's
//! transcript is relied on. The store keeps it and the client protocol carries it, so the type
//! lives here, where both may depend on it.

use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::id::{DriverId, InboxItemId, TaskId};
use crate::money::Usage;
use crate::time::Timestamp;

/// An entry's place in one agent's transcript. Counts from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pos(pub u64);

/// One thing in an agent's transcript, and the driver it came from.
///
/// An agent may serve several tasks at once, each in a driver of its own, so a thread is told by
/// the driver (its execution) and, for a subagent, by the tool call that spawned it, never by a
/// stretch of positions. Every field after `item` is absent from an entry written before threads
/// existed, which reads as a historical agent transcript: the whole of a driver's entries, with
/// no task, turn or subagent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Timestamp,
    pub driver: DriverId,
    pub item: Item,
    /// The task the driver acted for when this was recorded. `None` for the chief's turns on no
    /// task, and for entries written before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// The turn of the driver this belongs to, counted from 1, or `None` outside a turn (the start
    /// pack) and before it was kept. A subagent's entries carry the turn that spawned it, even
    /// when they arrive after that turn ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    /// For an entry of a subagent's own thread, the id of the tool call that spawned it, or
    /// `agent:<id>` with the harness's own id for it when no call could be joined to it. `None`
    /// for an entry of the driver's own thread, a subagent's start and end included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The harness's own id for what this says, such as a session file's row and block, scoped
    /// to the provider session. An entry whose source is already stored is not stored again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The last event of the project's log when this was stored: it came after that event and
    /// before the next. A thread puts the gate's steps among its entries by this, not by the
    /// clock, which cannot tell what happened first within one millisecond. `None` for an entry
    /// stored before it was kept, which is placed by its time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Seq>,
}

impl Entry {
    /// An entry of the driver's own thread with nothing else known about it.
    pub fn new(at: Timestamp, driver: DriverId, item: Item) -> Self {
        Self {
            at,
            driver,
            item,
            task: None,
            turn: None,
            parent: None,
            source: None,
            after: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    /// The first entry of each driver: the start pack it was started from, as it was given. It is
    /// the only record of it, so a driver's start can be read back whatever happened since.
    StartPack {
        text: String,
    },
    TurnStarted,
    /// What was given to the driver for the turn that just started, as it was given: the inbox
    /// items' words after redaction. A turn of an older build has none.
    Input {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inbox: Vec<InboxItemId>,
    },
    /// Text the model wrote.
    Text {
        text: String,
    },
    /// Reasoning the harness shows its user, as a summary or as the thought it exposes. Never
    /// reasoning it hides or seals: what an adapter cannot show a person is dropped before it
    /// reaches the log.
    Thinking {
        text: String,
    },
    ToolCall {
        /// Pairs the call with its result and its live output.
        call: String,
        name: String,
        input: serde_json::Value,
    },
    /// A piece of a running tool's terminal output, as it arrives. The Team tab shows these live;
    /// the `ToolResult` that follows carries the whole output.
    ToolOutput {
        call: String,
        chunk: String,
    },
    ToolResult {
        call: String,
        output: String,
        is_error: bool,
    },
    /// What the turn used, as the harness reported it.
    Usage {
        usage: Usage,
    },
    TurnEnded {
        how: TurnEnd,
    },
    /// Follows a new driver's start pack: the agent's work carries on in the same transcript, with
    /// the change marked. `from` is `None` for the agent's first driver.
    DriverChanged {
        from: Option<DriverId>,
    },
    /// The life of a subagent, in the thread of the driver that spawned it. Its own work is in
    /// entries whose `parent` is `call`.
    Subagent {
        /// The spawning tool call's id, or `agent:<id>` when none could be joined.
        call: String,
        event: SubEvent,
    },
}

/// What a subagent's `call` starts with when no tool call could be joined to it: the rest is the
/// harness's own id for it.
pub const UNATTRIBUTED_PREFIX: &str = "agent:";

/// What happened to a subagent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEvent {
    Started {
        /// The kind of agent, such as `general-purpose` or `Explore`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The harness's own id for the subagent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    Ended {
        how: SubEnd,
    },
    /// Its capture is not whole, and says why.
    Partial {
        why: Partial,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubEnd {
    Completed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    Failed {
        detail: String,
    },
}

/// Why a subagent's capture is not whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Partial {
    /// The harness gives only the summary it returns to the caller.
    SummaryOnly,
    /// Its work was seen, but no stable id joins it to the call that spawned it, so it is kept
    /// apart rather than guessed at.
    Unattributed,
    /// Something is missing or unreadable, such as a file that never appeared or two ids that
    /// disagree.
    Gap { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEnd {
    Completed,
    Failed {
        detail: String,
    },
    /// Stopped while running, by the daemon or the builder.
    Interrupted,
}
