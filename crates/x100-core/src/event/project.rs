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
use crate::driver::{Driver, DriverEvent};
use crate::effort::EffortRange;
use crate::environment::Environment;
use crate::event::Seq;
use crate::evidence::EvidenceItem;
use crate::file::FileRef;
use crate::git::CommitId;
use crate::harness::OneOffCall;
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, DriverId, EnvironmentId, EvidenceId, FileId, JobId,
    SpecDocId, SpecId, TaskId, TrialId,
};
use crate::job::{Job, JobEvent, ProjectJob};
use crate::ledger::{BudgetReached, Charge};
use crate::memory::{NoteName, SkillRef, SkillVersion};
use crate::message::Message;
use crate::objective::{Objective, Round, RoundEvent, RoundNo};
use crate::party::Party;
use crate::process::{Exposed, Process, ProcessEnd, ProcessName};
use crate::project::{Identity, Opened, SettingChange, Settings};
use crate::rating::ChiefRating;
use crate::review::{Approval, CheckRun, Remade};
use crate::sandbox::BuildOutput;
use crate::scratchpad::ScratchId;
use crate::signal::Reflection;
use crate::spec::{SpecDocument, SpecRevision, Specification};
use crate::task::{Opening, Task, TaskEvent};
use crate::team::TeamChanged;
use crate::time::Timestamp;
use crate::trial::{Trial, TrialEvent};

/// An event in one project's log.
///
/// A record with a state machine has a creation event carrying what never changes, and a variant
/// naming the record and carrying the machine's event, so replaying the log through the machines
/// checks it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEvent {
    /// Creating a project creates its CEO. A new project has no name, no intent and, unless it
    /// starts on an existing folder, no code directory: it is not set up.
    Created {
        ceo: AgentId,
        charter: String,
        effort: EffortRange,
        settings: Settings,
    },
    /// Where the project's code lives: its git repository, and what x100 writes there for people.
    /// Recorded at creation for an existing folder, or when the project is set up. It never moves.
    CodeDirSet {
        dir: PathBuf,
    },
    /// The existing repository the code directory was opened on, and what x100 added to it.
    /// Follows `CodeDirSet` at creation for an existing folder (R12).
    Opened(Opened),
    /// The CEO set the project up with `set_up_project`. The builder's task opens in the same
    /// append.
    SetUp(Identity),
    /// The chief initialized the project with `initialize_project`, once it has a name and an
    /// intent and, for an imported folder, its BRD, PRD and ADD have specifications. Until then no
    /// lead or worker is appended to the team; see [`crate::fold::ProjectState::admit`].
    ProjectInitialized,
    /// A later change to the name or the intent, by the CEO or the builder.
    Renamed(Identity),
    SettingChanged(SettingChange),
    /// The address of the project's development build, from `set_preview`.
    PreviewSet {
        url: String,
    },

    /// A lead named by `form_team` or a team change, or a worker started by `delegate`.
    AgentAdded(Agent),
    Agent {
        agent: AgentId,
        event: AgentEvent,
    },

    /// The router's choice, which names the driver it replaced if this is a handoff.
    DriverStarted(Driver),
    Driver {
        driver: DriverId,
        event: DriverEvent,
    },
    /// The daemon started a process in the agent's sandbox, from `start_process`.
    ProcessStarted(Process),
    /// The process's port is reachable on the builder's machine, from `start_process` with a
    /// port. Recorded after the process's start. It ends with the process's [`ProcessStopped`],
    /// which also clears the project's preview if it is this address.
    ///
    /// [`ProcessStopped`]: ProjectEvent::ProcessStopped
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
    /// The agent's worktree was committed to its hidden checkpoint ref at the end of a turn, or
    /// before a handoff.
    Checkpointed {
        agent: AgentId,
        commit: CommitId,
    },
    /// The daemon measured the agent's build output after one of its turns. Replaces the last
    /// figure.
    BuildOutputMeasured {
        agent: AgentId,
        output: BuildOutput,
    },
    /// The daemon removed one of an idle agent's cargo target directories because the disk was
    /// low. The Log shows which, whose, and how much it freed.
    BuildOutputRemoved {
        agent: AgentId,
        path: PathBuf,
        bytes: ByteCount,
    },
    /// The daemon, short of disk, left one of an agent's cargo target directories alone and says
    /// why: git tracks files in it, the agent is not idle any more, or it is no longer what it was
    /// when measured. Recorded once for each directory and reason, not at every try.
    BuildOutputKept {
        agent: AgentId,
        path: PathBuf,
        why: String,
    },
    /// Before a task goes to an agent that already exists, its delegator's branch is merged into the
    /// agent's, so it starts from current work. The builder's branch is the project's main branch.
    BranchRefreshed {
        agent: AgentId,
        from: Party,
        commit: CommitId,
    },
    OneOffCalled(OneOffCall),
    /// The builder's first message was rated, or could not be, before the chief's turn on it. The
    /// call and its charge, if one was made, and the chief's new effort range, unless its range
    /// was set before, are in the same append.
    ChiefRated(ChiefRating),
    Charged(Charge),
    BudgetReached(BudgetReached),

    /// Held for an agent's next input without changing its state or ending a wait.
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
    /// A comment on a task or a file, by the builder or an agent. The agent that owns what it is
    /// on is told in the same append, unless it wrote the comment itself.
    Commented(Comment),
    /// An accepted task's merge was made ready: `commit` is what landing it puts on its target,
    /// a merge whose first parent is the target as it was and whose second is the work. Nothing
    /// has moved yet. Made again when the target has moved on since.
    MergePrepared {
        task: TaskId,
        commit: CommitId,
    },
    /// The project's check command ran on a merge made ready for main. Boxed, as the largest
    /// event by far, so the others stay small.
    Checked(Box<CheckRun>),
    /// The project's after-merge command started, on the main in its `commit`. Only the daemon
    /// records it, when x100 merged into main or the builder asked for a run.
    AfterMergeStarted(AfterMergeStart),
    /// The run under way ended. `output` is the end of what it printed, credential values cut.
    /// Recorded once for each start, by the daemon that saw it end, or the next one.
    AfterMergeFinished {
        commit: CommitId,
        outcome: AfterMergeOutcome,
        output: String,
    },
    /// What the builder's approval of a held merge is of, in the same append as the approval:
    /// only that candidate, or one made again that carries the same change, may land on it.
    MergeApproved {
        task: TaskId,
        approval: Approval,
    },
    /// An approved merge was made again on a target that moved, and its change compared with the
    /// one approved. When it differs, the approved action fails in the same append, and the merge
    /// is ruled anew: held for review again.
    MergeRemade(Remade),
    MessageSent(Message),
    /// The builder changed the chat's pick for the chief, sending a message with it: `None` is
    /// Auto. Only the builder sets it.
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
    /// A request out the rules let through at low risk, recorded whole once it ended, in place of
    /// the proposal and the steps above. Logs written before it hold such requests step by step.
    RoutineEgress(RoutineEgress),

    SpecWritten(SpecRevision),
    FileAdded(FileRef),
    /// The builder removed a file to save space.
    FileRemoved {
        file: FileId,
    },

    MemoryWritten {
        agent: AgentId,
        note: NoteName,
        commit: CommitId,
    },
    /// An agent opened one of its notes, as the commit stood on its main branch then.
    NoteRead {
        agent: AgentId,
        note: NoteName,
        commit: CommitId,
    },
    SkillLoaded {
        agent: AgentId,
        skill: SkillRef,
        version: SkillVersion,
    },
    /// An agent wrote an entry in its own scratchpad, its short-term memory. `expires` is when it
    /// stops counting. The entry's time of writing is the event's.
    ScratchWritten {
        agent: AgentId,
        entry: ScratchId,
        text: String,
        expires: Option<Timestamp>,
    },
    /// An agent replaced an entry's text and time, and made it its newest.
    ScratchUpdated {
        agent: AgentId,
        entry: ScratchId,
        text: String,
        expires: Option<Timestamp>,
    },
    /// Entries left a scratchpad: its agent pruned them, or the manager of an agent did.
    ScratchPruned {
        agent: AgentId,
        entries: Vec<ScratchId>,
    },
    /// A manager copied an entry of `agent`'s scratchpad into the long-term note `note` of `into`,
    /// at `commit` on its main branch. `source` is the log event that wrote the entry. With
    /// `pruned`, the entry left the scratchpad in the same append.
    ScratchPromoted {
        agent: AgentId,
        entry: ScratchId,
        source: Seq,
        into: AgentId,
        note: NoteName,
        commit: CommitId,
        pruned: bool,
    },
    TrialProposed(Trial),
    Trial {
        trial: TrialId,
        event: TrialEvent,
    },
    /// A skill change reached the main branch. `trial` is the committed trial that put it there,
    /// or `None` for a change committed directly: the builder's, or reflection's with the
    /// project's "trial before commit" setting off.
    SkillCommitted {
        skill: SkillRef,
        version: SkillVersion,
        commit: CommitId,
        trial: Option<TrialId>,
    },
    /// A memory compaction reached the main branch, by a committed trial or, as for a skill,
    /// directly.
    MemoryCompacted {
        agent: AgentId,
        commit: CommitId,
        trial: Option<TrialId>,
    },

    CredentialUsed(CredentialUse),

    /// The builder set the project's objective, or changed it. `hidden` is the directory the
    /// daemon keeps for the command's hidden files, which no agent's sandbox shows.
    ObjectiveSet {
        objective: Objective,
        hidden: PathBuf,
    },
    /// The builder cleared the objective. An open round is dropped in the same append.
    ObjectiveCleared,
    /// A round began: the first when the objective is set, each later one when the last is scored.
    RoundOpened(Round),
    Round {
        round: RoundNo,
        event: RoundEvent,
    },

    /// The task just opened for the chief is a reflection, started for this reason. It covers
    /// the signals made since the last reflection started.
    ReflectionStarted(Reflection),

    /// The builder paused the project: no turn starts and no driver is started until it is
    /// resumed. A turn already running is left to end.
    Paused,
    /// The builder resumed the project. The deadlines that fell in the pause move later by the
    /// time it held, so nothing is failed for it.
    Resumed,
    /// The builder stopped a task or an agent. Recorded before the drivers it ends, so a daemon
    /// that dies between the two still holds the stop when it starts again.
    Stopped(Stop),
    /// The builder started stopped work again: the stop on `target` is lifted, and the same
    /// agents carry on with the same tasks.
    StartedAgain {
        target: StopTarget,
    },

    /// A change to the team after the first, applied whole: approved by the builder, applied by
    /// the chief under the project's setting, or a revert by the builder. Its steps are applied
    /// as the events they stand for. Before R3 an approved change was those events alone.
    TeamChanged(TeamChanged),

    /// The builder gave the project's agents a path outside the project (R16): by `@` in a
    /// message, in the same append, before the message reaches the chief; or by approving an
    /// agent's request, as the request is carried out. Never by anyone else.
    AccessGranted(Grant),
    /// The builder took a grant back. Every sandbox of the project stops showing it.
    AccessRevoked {
        path: PathBuf,
    },

    /// A first-class specification document created or updated by the chief.
    SpecDocumentWritten(SpecDocument),
    SpecDocumentRemoved {
        doc: SpecDocId,
    },
    /// A first-class specification created or updated by the chief.
    SpecificationWritten(Specification),
    SpecificationRemoved {
        spec: SpecId,
    },
    /// Explicit ordering of specifications within a document.
    SpecificationReordered {
        doc: SpecDocId,
        order: Vec<SpecId>,
    },

    /// A git codebase added to the project.
    CodebaseAdded(Codebase),
    CodebaseRemoved {
        codebase: CodebaseId,
    },
    /// A per-task branch created in a codebase.
    BranchCreated(Branch),
    BranchUpdated {
        branch: BranchId,
        head: CommitId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<BranchStatus>,
    },
    /// A commit recorded on a codebase branch for a task.
    CommitRecorded(CommitRecord),

    /// A local or Homebox remote environment added, updated, or removed.
    EnvironmentAdded(Environment),
    EnvironmentUpdated(Environment),
    EnvironmentRemoved {
        environment: EnvironmentId,
    },

    /// A first-class piece of evidence captured on an environment for a task.
    EvidenceRecorded(EvidenceItem),
    EvidenceRemoved {
        evidence: EvidenceId,
    },

    /// What a one-off migration took out of the log, in the place of the row it replaced, so
    /// every sequence number after it, and every reference to one, stays as it was. `migration`
    /// names the migration by its date, and `what` says what the row was, such as `driver_set`.
    /// It changes nothing.
    Removed {
        migration: String,
        what: String,
    },
}
