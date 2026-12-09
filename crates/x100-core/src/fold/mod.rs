mod admission;
mod daemon;
mod project;
mod records;
mod views;

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub use admission::{NotReusable, OverBound};
pub use daemon::{
    BlockedRecord, CoolOffRecord, CredentialRecord, DaemonPart, DaemonState, ProjectEntry,
};
pub use project::{
    Act, CurvePoint, Denial, GrantRecord, Key, MergeStage, MergeView, ObjectiveRecord, Project,
    ProjectPart, ProjectState, Rollup, RoundRecord, StopRecord, Stuck, Waiting, WaitingKind,
    requested,
};
pub use records::{
    ActionRecord, AgentRecord, Answer, Approved, Candidate, ChatEntry, ChatItem, EvidenceEntry,
    FileRecord, JobRecord, LeaseRecord, LoadedSkill, MessageRecord, Queueing, ReflectionRecord,
    RunRecord, RunningProcess, SkillRecord, Spent, TaskOutcome, TaskRecord,
};
pub use views::{
    AgentGroup, BudgetLine, BudgetView, CacheSummary, GroupCache, RunPhase, RunRow, Slots,
};

use crate::Rejected;
use crate::effort::{Effort, EffortRange};
use crate::event::Seq;
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, CredentialRef, EnvironmentId, EvidenceId, FileId,
    HarnessId, JobId, MachineId, MessageId, ProjectId, RunId, TaskId,
};
use crate::inbox::InboxError;
use crate::run::Lease;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Record {
    Agent(AgentId),
    Run(RunId),
    Lease(Lease),
    Task(TaskId),
    Message(MessageId),
    Job(JobId),
    Action(ActionId),
    Codebase(CodebaseId),
    Branch(BranchId),
    Environment(EnvironmentId),
    Evidence(EvidenceId),
    File(FileId),
    Machine(MachineId),
    Harness(HarnessId),
    Credential(CredentialRef),
    Project(ProjectId),
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Record::Agent(id) => write!(f, "agent {id}"),
            Record::Run(id) => write!(f, "run {id}"),
            Record::Lease(id) => write!(f, "lease {id}"),
            Record::Task(id) => write!(f, "task {id}"),
            Record::Message(id) => write!(f, "message {id}"),
            Record::Job(id) => write!(f, "job {id}"),
            Record::Action(id) => write!(f, "action {id}"),
            Record::Codebase(id) => write!(f, "codebase {id}"),
            Record::Branch(id) => write!(f, "branch {id}"),
            Record::Environment(id) => write!(f, "environment {id}"),
            Record::Evidence(id) => write!(f, "evidence {id}"),
            Record::File(id) => write!(f, "file {id}"),
            Record::Machine(id) => write!(f, "machine {id}"),
            Record::Harness(id) => write!(f, "harness {id}"),
            Record::Credential(id) => write!(f, "credential {id}"),
            Record::Project(id) => write!(f, "project {id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes<P> {
    pub parts: BTreeSet<P>,
    pub records: BTreeSet<Record>,
}

impl<P: Ord> Changes<P> {
    fn new() -> Self {
        Self {
            parts: BTreeSet::new(),
            records: BTreeSet::new(),
        }
    }

    fn part(&mut self, part: P) -> &mut Self {
        self.parts.insert(part);
        self
    }

    fn record(&mut self, record: Record) -> &mut Self {
        self.records.insert(record);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldError {
    pub seq: Seq,
    pub record: Option<Record>,
    pub cause: Box<Corrupt>,
}

impl fmt::Display for FoldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event {}", self.seq.0)?;
        if let Some(record) = self.record {
            write!(f, " on {record}")?;
        }
        write!(f, ": {}", self.cause)
    }
}

impl std::error::Error for FoldError {}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Corrupt {
    #[error("{0}")]
    InvalidBuilderEdit(String),
    #[error("expected event {} next", .expected.0)]
    OutOfOrder { expected: Seq },
    #[error("the log does not start by creating the project")]
    NotCreated,
    #[error("the project was already created")]
    AlreadyCreated,
    #[error("the project has no code directory")]
    NoCodeDirectory,
    #[error("the project's code directory is set already, and it never moves")]
    CodeDirAlreadySet,
    #[error(transparent)]
    Rejected(#[from] Rejected),
    #[error("{0} is retired")]
    Retired(AgentId),
    #[error("{0} is not on the project")]
    NotAnAgent(AgentId),
    #[error(transparent)]
    Inbox(#[from] InboxError),
    #[error("{0}")]
    EnvironmentHttpAuthority(&'static str),
    #[error("no such record")]
    Unknown,
    #[error("the record already exists")]
    Duplicate,
    #[error("{0} is still live, so its run gets no other lease")]
    SecondLiveLease(Lease),
    #[error("{0} is open already for this agent and task")]
    SecondOpenRun(RunId),
    #[error("{0} is live already, and an agent holds one live lease at a time")]
    AgentFull(Lease),
    #[error("lease generation {expected} must be granted next")]
    GenerationOutOfOrder { expected: u32 },
    #[error("run {0} is closed: it gets no new lease and starts no turn")]
    RunClosed(RunId),
    #[error("run {0} would open for a task its agent no longer holds")]
    RunOver(RunId),
    #[error("run {0} cannot be continued: it must be a closed Work run of the same agent")]
    NotContinuable(RunId),
    #[error(transparent)]
    Fenced(#[from] crate::run::Fenced),
    #[error("a connection at {effort:?} is outside the project's effort range {range:?}")]
    OutOfRange { effort: Effort, range: EffortRange },
    #[error("the project has no objective")]
    NoObjective,
    #[error("round {expected} must open next")]
    RoundOutOfOrder { expected: crate::objective::RoundNo },
    #[error("the last round is still open, or not scored or dropped yet")]
    RoundStillOn,
    #[error("there is no round {0}")]
    NoSuchRound(crate::objective::RoundNo),
    #[error("the project is paused already")]
    AlreadyPaused,
    #[error("the project is not paused")]
    NotPaused,
    #[error("that is stopped already")]
    AlreadyStopped,
    #[error("that is not stopped")]
    NotStopped,
    #[error("only the builder does this")]
    BuildersOnly,
    #[error("only the daemon records this")]
    DaemonsOnly,
    #[error("an after-merge run is under way already")]
    AfterMergeRunning,
    #[error("no after-merge run is under way")]
    AfterMergeNotRunning,
    #[error("the name {0:?} is the project lead's")]
    LeadsName(String),
}

type Fail = (Option<Record>, Corrupt);

fn on<E: Into<Corrupt>>(record: Record) -> impl FnOnce(E) -> Fail {
    move |e| (Some(record), e.into())
}

fn unknown(record: Record) -> Fail {
    (Some(record), Corrupt::Unknown)
}

fn expected_after(last: Option<Seq>) -> Seq {
    Seq(last.map_or(1, |s| s.0 + 1))
}
