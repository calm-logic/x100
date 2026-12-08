use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::access::Grant;
use crate::action::{Action, ActionEvent, RoutineEgress};
use crate::after_merge::{AfterMergeOutcome, AfterMergeStart};
use crate::agent::{Agent, AgentEvent};
use crate::capacity::ByteCount;
use crate::codebase::{Branch, BranchStatus, Codebase, CommitRecord};
use crate::comment::Comment;
use crate::control::{Stop, StopTarget};
use crate::credential::CredentialUse;
use crate::effort::EffortRange;
use crate::environment::Environment;
use crate::evidence::EvidenceItem;
use crate::file::FileRef;
use crate::git::CommitId;
use crate::harness::OneOffCall;
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, EnvironmentId, EvidenceId, FileId, JobId, RunId,
    SpecDocId, SpecId, TaskId,
};
use crate::job::{Job, JobEvent, ProjectJob};
use crate::ledger::{BudgetReached, Charge};
use crate::message::Message;
use crate::objective::{Objective, Round, RoundEvent, RoundNo};
use crate::party::Party;
use crate::process::{Exposed, Process, ProcessEnd, ProcessName};
use crate::project::{Identity, Opened, SettingChange, Settings};
use crate::rating::ChiefRating;
use crate::review::{Approval, CheckRun, Remade};
use crate::run::{Lease, LeaseEvent, LeaseGrant, Run, RunEvent};
use crate::sandbox::BuildOutput;
use crate::signal::Reflection;
use crate::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use crate::spec::{SpecDocument, SpecRevision, Specification};
use crate::task::{Opening, Task, TaskEvent};
use crate::team::TeamChanged;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEvent {
    Created {
        name: String,
        ceo: AgentId,
        charter: String,
        effort: EffortRange,
        settings: Settings,
    },
    CodeDirSet {
        dir: PathBuf,
    },
    Opened(Opened),
    Renamed(Identity),
    SettingChanged(SettingChange),
    PreviewSet {
        url: String,
    },

    AgentAdded(Agent),
    Agent {
        agent: AgentId,
        event: AgentEvent,
    },

    RunOpened(Run),
    Run {
        run: RunId,
        event: RunEvent,
    },
    Lease {
        lease: Lease,
        event: LeaseEvent,
    },
    ProcessStarted(Process),
    PortExposed {
        agent: AgentId,
        name: ProcessName,
        exposed: Exposed,
    },
    ProcessStopped {
        agent: AgentId,
        name: ProcessName,
        end: ProcessEnd,
    },
    BuildOutputMeasured {
        agent: AgentId,
        output: BuildOutput,
    },
    BuildOutputRemoved {
        agent: AgentId,
        path: PathBuf,
        bytes: ByteCount,
    },
    BuildOutputKept {
        agent: AgentId,
        path: PathBuf,
        why: String,
    },
    BranchRefreshed {
        agent: AgentId,
        from: Party,
        commit: CommitId,
    },
    OneOffCalled(OneOffCall),
    ChiefRated(ChiefRating),
    Charged(Charge),
    BudgetReached(BudgetReached),

    BuilderNotice {
        agent: AgentId,
        item: crate::id::InboxItemId,
        what: crate::inbox::InboxItem,
    },
    BuilderTaskEdited {
        task: TaskId,
        request_id: Option<String>,
        fields: crate::builder_edit::IssueFields,
    },
    TaskOpened {
        task: Task,
        opening: Opening,
    },
    Task {
        task: TaskId,
        event: TaskEvent,
    },
    Commented(Comment),
    MergePrepared {
        task: TaskId,
        commit: CommitId,
    },
    Checked(Box<CheckRun>),
    AfterMergeStarted(AfterMergeStart),
    AfterMergeFinished {
        commit: CommitId,
        outcome: AfterMergeOutcome,
        output: String,
    },
    MergeApproved {
        task: TaskId,
        approval: Approval,
    },
    MergeRemade(Remade),
    MessageSent(Message),
    ChatPickSet(Option<crate::message::ChatPick>),
    JobScheduled(Job<ProjectJob>),
    Job {
        job: JobId,
        event: JobEvent,
    },

    ActionProposed(Action),
    Action {
        action: ActionId,
        event: ActionEvent,
    },
    RoutineEgress(RoutineEgress),

    SpecWritten(SpecRevision),
    FileAdded(FileRef),
    FileRemoved {
        file: FileId,
    },

    SkillLoaded {
        agent: AgentId,
        skill: SkillName,
        origin: SkillOrigin,
        version: SkillVersion,
        revision: Option<CommitId>,
    },
    SkillCommitted {
        scope: SkillScope,
        skill: SkillName,
        version: SkillVersion,
        commit: CommitId,
    },

    CredentialUsed(CredentialUse),

    ObjectiveSet {
        objective: Objective,
        hidden: PathBuf,
    },
    ObjectiveCleared,
    RoundOpened(Round),
    Round {
        round: RoundNo,
        event: RoundEvent,
    },

    ReflectionStarted(Reflection),

    Paused,
    Resumed,
    Stopped(Stop),
    StartedAgain {
        target: StopTarget,
    },

    TeamChanged(TeamChanged),

    AccessGranted(Grant),
    AccessRevoked {
        path: PathBuf,
    },

    SpecDocumentWritten(SpecDocument),
    SpecDocumentRemoved {
        doc: SpecDocId,
    },
    SpecificationWritten(Specification),
    SpecificationRemoved {
        spec: SpecId,
    },
    SpecificationReordered {
        doc: SpecDocId,
        order: Vec<SpecId>,
    },

    CodebaseAdded(Codebase),
    CodebaseRemoved {
        codebase: CodebaseId,
    },
    BranchCreated(Branch),
    BranchUpdated {
        branch: BranchId,
        head: CommitId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<BranchStatus>,
    },
    CommitRecorded(CommitRecord),

    EnvironmentAdded(Environment),
    EnvironmentUpdated(Environment),
    EnvironmentRemoved {
        environment: EnvironmentId,
    },

    EnvironmentHttpConfigured {
        environment: EnvironmentId,
        capability: Option<Box<crate::environment::http::HttpCapability>>,
    },
    EnvironmentHttpReconciled {
        operation: ActionId,
    },

    EvidenceRecorded(EvidenceItem),
    EvidenceRemoved {
        evidence: EvidenceId,
    },
}

impl ProjectEvent {
    pub fn granted(&self) -> Option<(Lease, &LeaseGrant)> {
        match self {
            ProjectEvent::Run {
                run,
                event: RunEvent::LeaseGranted { generation, grant },
            } => Some((
                Lease {
                    run: *run,
                    generation: *generation,
                },
                grant,
            )),
            _ => None,
        }
    }
}
