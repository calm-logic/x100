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
use crate::environment::Environment;
use crate::evidence::EvidenceItem;
use crate::file::FileRef;
use crate::git::CommitId;
use crate::harness::OneOffCall;
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, EnvironmentId, EvidenceId, FileId, JobId, RunId,
    TaskId,
};
use crate::job::{Job, JobEvent, ProjectJob};
use crate::ledger::Charge;
use crate::message::Message;
use crate::party::Party;
use crate::process::{Exposed, Process, ProcessEnd, ProcessName};
use crate::project::{Identity, Opened, SettingChange, Settings};
use crate::review::{Approval, CheckRun, Remade};
use crate::run::{Lease, LeaseEvent, LeaseGrant, Run, RunEvent};
use crate::sandbox::BuildOutput;
use crate::signal::Reflection;
use crate::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use crate::task::{Opening, Task, TaskEvent};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEvent {
    Created {
        name: String,
        lead: AgentId,
        settings: Settings,
    },
    CodeDirSet {
        dir: PathBuf,
    },
    Opened(Opened),
    Renamed(Identity),
    ConversationEdited {
        root: crate::id::MessageId,
        edit: crate::message::ConversationEdit,
    },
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
    Charged(Charge),
    BudgetSpent,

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
        run: RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<TaskId>,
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
        run: RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<TaskId>,
        approval: Approval,
    },
    MergeRemade(Remade),
    MessageSent(Message),
    ChatPickSet(Option<crate::message::ChatPick>),
    AgentPickSet {
        agent: AgentId,
        pick: Option<crate::message::ChatPick>,
    },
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

    ReflectionStarted(Reflection),

    Paused,
    Resumed,
    Stopped(Stop),
    StartedAgain {
        target: StopTarget,
    },

    AccessGranted(Grant),
    AccessRevoked {
        path: PathBuf,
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

    RemoteRunEnded {
        action: ActionId,
        result: crate::environment::remote::RemoteResult,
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
