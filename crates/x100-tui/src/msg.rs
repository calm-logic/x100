//! What background work hands back to the interface loop.

use x100_client::ClientError;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::file::FileRef;
use x100_core::id::{AgentId, DriverId, ProjectId};
use x100_core::terminal::Chunk;
use x100_core::thread::{Row, ThreadInfo, ThreadKey};
use x100_proto::Skills;

use crate::app::MemoryRead;
use crate::logfeed::Read;

pub enum Msg {
    /// A message the daemon refused, given back to the box it was written in.
    Unsent {
        project: ProjectId,
        body: String,
        error: String,
    },
    /// A page of a merge's diff, read for its review.
    Diff {
        project: ProjectId,
        task: x100_core::id::TaskId,
        page: usize,
        result: Result<x100_core::review::MergeDiff, ClientError>,
    },
    /// The agent's threads, listed.
    Threads {
        token: u64,
        result: Result<Vec<ThreadInfo>, ClientError>,
    },
    /// The runs that acted for a task, listed for its thread.
    TaskRuns {
        project: ProjectId,
        task: x100_core::id::TaskId,
        result: Result<Vec<ThreadInfo>, ClientError>,
    },
    /// Whether the thread is being followed, or why it is not.
    OlderRun {
        token: u64,
        key: x100_core::thread::ThreadKey,
        result: Result<x100_core::thread::View, x100_client::ClientError>,
    },
    ThreadFollow {
        token: u64,
        key: ThreadKey,
        notice: Option<String>,
    },
    /// A row of the thread followed.
    ThreadRow {
        token: u64,
        key: ThreadKey,
        row: Row,
    },
    /// A terminal driver's subscription was taken.
    TerminalOpened {
        token: u64,
        driver: DriverId,
    },
    Chunk {
        token: u64,
        driver: DriverId,
        chunk: Chunk,
    },
    /// The daemon will not show this driver's terminal.
    TerminalRefused {
        token: u64,
        driver: DriverId,
        no_terminal: bool,
        error: String,
    },
    Log {
        project: ProjectId,
        read: Read,
        result: Result<Vec<Envelope<ProjectEvent>>, ClientError>,
    },
    Memories {
        agent: AgentId,
        result: Result<MemoryRead, ClientError>,
    },
    Skills {
        agent: AgentId,
        result: Result<Skills, ClientError>,
    },
    /// A project was made and its first message sent.
    Started(Result<ProjectId, ClientError>),
    Uploaded(FileRef),
    Notice(String),
    /// The daemon's answer to a change of one of its own settings.
    DaemonSetting {
        field: x100_client::daemon_settings::Field,
        result: Result<(), ClientError>,
    },
    Integration(crate::integrations::Arrived),
    /// The machine's room, asked for while the Budget tab is open.
    Room(Result<x100_proto::MachineRoom, ClientError>),
}
