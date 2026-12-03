//! The folds: the functions that turn a log into the state each tab shows, so the daemon and every
//! client compute it with the same code.
//!
//! There are two states, [`ProjectState`] from a project's log and [`DaemonState`] from the
//! daemon's. Each starts at `Default` and takes events one at a time through `apply`. A state is
//! plain data: it can be sent as a snapshot, and a client that applies the later events to it gets
//! the state the whole log gives.
//!
//! Folding depends only on the events. There is no clock and no randomness here, and every map is
//! ordered, so the same log gives the same state, byte for byte once serialised.
//!
//! The store appends only valid events, so an event the fold cannot apply means the log is corrupt:
//! a machine rejects it, it names a record that does not exist, or it breaks a rule of the team or
//! the budgets. `apply` then returns a [`FoldError`] naming the event and the record, and never
//! skips it. A state that returned an error is part-way through that event and must be discarded.
//!
//! A rule that binds only new events, which a log written before the rule may break, is a rule of
//! admission instead: [`ProjectState::admit`] judges an event against the state before it, and the
//! store calls it before `apply` on every append but never on replay. Initialization is one: a log
//! from before it holds a team and no `ProjectInitialized`, and still folds.

mod daemon;
mod project;
mod records;
mod views;

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub use daemon::{
    BlockedRecord, CoolOffRecord, CredentialRecord, DaemonPart, DaemonState, ProjectEntry,
};
pub use project::{
    Act, CannotRevert, ChangedBy, CurvePoint, Denial, FirstMessage, GrantRecord, Key, MergeStage,
    MergeView, ObjectiveRecord, Project, ProjectPart, ProjectState, Rollup, RoundRecord,
    StopRecord, Stuck, TeamChangeRecord, Waiting, WaitingKind, requested,
};
pub use records::{
    ActionRecord, AgentRecord, Answer, Approved, Candidate, ChatEntry, ChatItem, DriverRecord,
    EvidenceEntry, FileRecord, JobRecord, LoadedSkill, MessageRecord, Queueing, ReflectionRecord,
    RunningProcess, SkillRecord, SpecDocRecord, SpecItemRecord, SpecRecord, Spent, TaskOutcome,
    TaskRecord, TrialRecord,
};
pub use views::{BudgetLine, BudgetView, CacheSummary, RoleCache, RoleGroup, Slots, TeamRow};

use crate::Rejected;
use crate::effort::{Effort, EffortRange};
use crate::event::Seq;
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, CredentialRef, DriverId, EnvironmentId, EvidenceId,
    FileId, HarnessId, JobId, MachineId, MessageId, ProjectId, SpecDocId, SpecId, TaskId, TrialId,
};
use crate::inbox::InboxError;
use crate::ledger::LeadsOverTotal;
use crate::spec::SpecKind;
use crate::team::TeamError;

/// One record of either log, as named in changes and errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Record {
    Agent(AgentId),
    Driver(DriverId),
    Task(TaskId),
    Message(MessageId),
    Job(JobId),
    Action(ActionId),
    Spec(SpecKind),
    SpecDoc(SpecDocId),
    SpecEntity(SpecId),
    Codebase(CodebaseId),
    Branch(BranchId),
    Environment(EnvironmentId),
    Evidence(EvidenceId),
    File(FileId),
    Trial(TrialId),
    Machine(MachineId),
    Harness(HarnessId),
    Credential(CredentialRef),
    Project(ProjectId),
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Record::Agent(id) => write!(f, "worker {id}"),
            Record::Driver(id) => write!(f, "agent {id}"),
            Record::Task(id) => write!(f, "task {id}"),
            Record::Message(id) => write!(f, "message {id}"),
            Record::Job(id) => write!(f, "job {id}"),
            Record::Action(id) => write!(f, "action {id}"),
            Record::Spec(kind) => write!(f, "spec {kind:?}"),
            Record::SpecDoc(id) => write!(f, "spec document {id}"),
            Record::SpecEntity(id) => write!(f, "specification {id}"),
            Record::Codebase(id) => write!(f, "codebase {id}"),
            Record::Branch(id) => write!(f, "branch {id}"),
            Record::Environment(id) => write!(f, "environment {id}"),
            Record::Evidence(id) => write!(f, "evidence {id}"),
            Record::File(id) => write!(f, "file {id}"),
            Record::Trial(id) => write!(f, "trial {id}"),
            Record::Machine(id) => write!(f, "machine {id}"),
            Record::Harness(id) => write!(f, "harness {id}"),
            Record::Credential(id) => write!(f, "credential {id}"),
            Record::Project(id) => write!(f, "project {id}"),
        }
    }
}

/// What one event changed, so an interface redraws only that and puts a dot on a tab that is not
/// open. `P` names the parts of the interface: [`ProjectPart`] or [`DaemonPart`].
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

/// An event the fold could not apply, so the log is corrupt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldError {
    pub seq: Seq,
    /// The record the event is about, where it names one.
    pub record: Option<Record>,
    pub cause: Corrupt,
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
    #[error("the project is not set up yet")]
    NotSetUp,
    #[error("the project was already set up")]
    AlreadySetUp,
    #[error("the project is not initialized yet: its team waits for `initialize_project`")]
    NotInitialized,
    #[error("the project was initialized already")]
    AlreadyInitialized,
    #[error("the project cannot be initialized yet: {0}")]
    NotReadyToInitialize(String),
    #[error("the project's code directory is set already, and it never moves")]
    CodeDirAlreadySet,
    #[error(transparent)]
    Rejected(#[from] Rejected),
    #[error(transparent)]
    Team(#[from] TeamError),
    #[error(transparent)]
    Inbox(#[from] InboxError),
    #[error(transparent)]
    Budgets(#[from] LeadsOverTotal),
    #[error("no such record")]
    Unknown,
    #[error("the record already exists")]
    Duplicate,
    #[error("{0} already acts for this agent")]
    SecondDriver(DriverId),
    #[error("a driver at {effort:?} is outside its agent's range {range:?}")]
    OutOfRange { effort: Effort, range: EffortRange },
    /// A specification written with no title, or a title that is only its code. Refused when it
    /// is written; a log written before the rule still reads.
    #[error("a specification needs a title: {0}")]
    Untitled(String),
    #[error(transparent)]
    Scratchpad(#[from] crate::scratchpad::ScratchError),
    #[error("an agent's scratchpad is written and updated by that agent alone")]
    NotYourScratchpad,
    #[error("only a committed trial changes skills and memories")]
    TrialNotCommitted,
    #[error("the project has no objective")]
    NoObjective,
    #[error("round {expected} must open next")]
    RoundOutOfOrder { expected: crate::objective::RoundNo },
    #[error("the last round is still open, or not scored or dropped yet")]
    RoundStillOn,
    #[error("there is no round {0}")]
    NoSuchRound(crate::objective::RoundNo),
    #[error("nothing of the builder's waits for this rating")]
    RatingNotDue,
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
    #[error("the change to the team at event {} cannot be reverted", .0.0)]
    NotRevertible(Seq),
    #[error("a team change's step does not match what it says it replaced")]
    NotAsStated,
    #[error("the chief's own change to the team cites no signal, or an event that made none")]
    NotSignals,
}

/// A fold step's failure before the event's place in the log is known.
type Fail = (Option<Record>, Corrupt);

/// Names `record` in a failure.
fn on<E: Into<Corrupt>>(record: Record) -> impl FnOnce(E) -> Fail {
    move |e| (Some(record), e.into())
}

/// The record a lookup by `record` did not find.
fn unknown(record: Record) -> Fail {
    (Some(record), Corrupt::Unknown)
}

/// The sequence number that must come after `last`. Each log counts from 1.
fn expected_after(last: Option<Seq>) -> Seq {
    Seq(last.map_or(1, |s| s.0 + 1))
}
