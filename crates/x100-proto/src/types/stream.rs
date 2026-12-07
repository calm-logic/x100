use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, DriverId, ProjectId};
use x100_core::terminal::{Chunk, TermPos};
use x100_core::thread::{Pos, ThreadItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogId {
    Daemon,
    Project(ProjectId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SubscriptionId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cursor {
    pub daemon: Option<Seq>,
    pub projects: BTreeMap<ProjectId, Seq>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub daemon: DaemonState,
    pub projects: BTreeMap<ProjectId, ProjectState>,
}

impl Snapshot {
    pub fn cursor(&self) -> Cursor {
        Cursor {
            daemon: self.daemon.seq(),
            projects: self
                .projects
                .iter()
                .filter_map(|(id, s)| s.seq().map(|q| (*id, q)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribe {
    pub resume: Option<Cursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: SubscriptionId,
    pub snapshot: Option<Snapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsubscribe {
    pub subscription: SubscriptionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "order", rename_all = "snake_case")]
pub enum Page {
    NewestFirst { before: Option<Seq>, limit: u32 },
    OldestFirst { after: Option<Seq>, limit: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadLog {
    pub log: LogId,
    pub page: Page,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "log", rename_all = "snake_case")]
pub enum LogPage {
    Daemon { events: Vec<Envelope<DaemonEvent>> },
    Project { events: Vec<Envelope<ProjectEvent>> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTranscript {
    pub project: ProjectId,
    pub agent: AgentId,
    pub after: Option<Pos>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionedEntry {
    pub position: Pos,
    pub entry: ThreadItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptPage {
    pub entries: Vec<PositionedEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeTranscript {
    pub project: ProjectId,
    pub agent: AgentId,
    pub after: Option<Pos>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSubscribed {
    pub subscription: SubscriptionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTerminal {
    pub project: ProjectId,
    pub driver: DriverId,
    pub after: Option<TermPos>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionedChunk {
    pub position: TermPos,
    pub chunk: Chunk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalPage {
    pub chunks: Vec<PositionedChunk>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeTerminal {
    pub project: ProjectId,
    pub driver: DriverId,
    pub after: Option<TermPos>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSubscribed {
    pub subscription: SubscriptionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResizeTerminal {
    pub project: ProjectId,
    pub driver: DriverId,
    pub cols: u16,
    pub rows: u16,
}

impl ResizeTerminal {
    pub const MIN: (u16, u16) = (20, 5);
    pub const MAX: (u16, u16) = (1000, 500);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedBecause {
    Lagged,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "log", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum EventNotice {
    Daemon {
        subscription: SubscriptionId,
        envelope: Envelope<DaemonEvent>,
    },
    Project {
        subscription: SubscriptionId,
        project: ProjectId,
        envelope: Envelope<ProjectEvent>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptNotice {
    pub subscription: SubscriptionId,
    pub position: Pos,
    pub entry: ThreadItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNotice {
    pub subscription: SubscriptionId,
    pub position: TermPos,
    pub chunk: Chunk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionClosed {
    pub subscription: SubscriptionId,
    pub because: ClosedBecause,
}
