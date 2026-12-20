use x100_client::ClientError;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::file::FileRef;
use x100_core::id::ProjectId;
use x100_core::run::Lease;
use x100_core::terminal::Chunk;
use x100_core::thread::{ThreadInfo, ThreadItem, ThreadKey};

use crate::draft::Draft;
use crate::logfeed::Read;

pub enum Msg {
    FilesFound {
        project: ProjectId,
        from: x100_proto::FileFrom,
        paths: Vec<String>,
        found: Option<x100_proto::FoundPaths>,
    },
    FileRead {
        project: ProjectId,
        found: x100_proto::FoundPath,
        offset: u64,
        result: Result<x100_proto::PathContent, ClientError>,
    },
    Sent {
        project: ProjectId,
        target: x100_core::message::ChatTarget,
        draft: Box<Draft>,
        result: Result<x100_core::id::MessageId, ClientError>,
    },
    Diff {
        project: ProjectId,
        task: x100_core::id::TaskId,
        page: usize,
        result: Result<x100_core::review::MergeDiff, ClientError>,
    },
    Threads {
        token: u64,
        result: Result<Vec<ThreadInfo>, ClientError>,
    },
    TaskRuns {
        project: ProjectId,
        task: x100_core::id::TaskId,
        result: Result<Vec<ThreadInfo>, ClientError>,
    },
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
    ThreadRow {
        token: u64,
        key: ThreadKey,
        row: Box<ThreadItem>,
    },
    LeadRow {
        token: u64,
        row: Box<ThreadItem>,
    },
    TerminalOpened {
        token: u64,
        lease: Lease,
    },
    Chunk {
        token: u64,
        lease: Lease,
        chunk: Chunk,
    },
    TerminalRefused {
        token: u64,
        lease: Lease,
        no_terminal: bool,
        error: String,
    },
    Log {
        project: ProjectId,
        read: Read,
        result: Result<Vec<Envelope<ProjectEvent>>, ClientError>,
    },
    Specs {
        project: ProjectId,
        result: Result<x100_core::spec::SpecList, ClientError>,
    },
    SpecFiles {
        project: ProjectId,
        at: x100_client::spec_files::MainAt,
        result: Result<x100_core::spec::SpecList, ClientError>,
    },
    SpecText {
        project: ProjectId,
        result: Result<x100_core::spec::SpecText, ClientError>,
    },
    Started(Result<ProjectId, ClientError>),
    Uploaded {
        project: ProjectId,
        draft: u64,
        result: Result<FileRef, String>,
    },
    Notice(String),
    DaemonSetting {
        field: x100_client::daemon_settings::Field,
        result: Result<(), ClientError>,
    },
    Integration(crate::integrations::Arrived),
    Room(Result<x100_proto::MachineRoom, ClientError>),
    Tools(
        ProjectId,
        Result<x100_core::tool_usage::ToolUsage, ClientError>,
    ),
}
