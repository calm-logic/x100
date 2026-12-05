//! The tools the daemon serves to every driver over MCP, as calls with their arguments. Every call
//! is an [`crate::action::Action`], so the gate sees it and the log records it.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment::Target as CommentTarget;
use crate::effort::{Effort, EffortRange};
use crate::environment::{EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use crate::event::Seq;
use crate::evidence::{EvidenceDraft, EvidenceKind, Step, Target};
use crate::file::ContentHash;
use crate::harness::ModelChoice;
use crate::id::{
    AgentId, CodebaseId, CommentId, EnvironmentId, FileId, JobId, MessageId, SpecDocId, SpecId,
    TaskId,
};
use crate::job::Schedule;
use crate::memory::MemoryChange;
use crate::memory::{NoteName, SkillRef};
use crate::money::Money;
use crate::process::ProcessName;
use crate::scratchpad::ScratchId;
use crate::size::Size;
use crate::spec::{SpecKind, SpecPart, SpecStatus};
use crate::task::{Covered, Progress, Verdict};
use crate::team::{LeadSpec, TeamChange};
use crate::time::Timestamp;

/// A first-class specification as an agent names it: its id (`spc_...`) or its code (`PRD-105`).
/// The daemon resolves it against the project's specs when the call is planned, so the task stores
/// the canonical id. A stored call keeps the name as it was given.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpecRef(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCall {
    /// Give a task to one of the agent's children, or start a new worker to take it.
    Delegate {
        to: Delegatee,
        task: Delegated,
        effort: Effort,
        /// Its place in the queue when capacity is short. A call recorded before priorities
        /// existed made it normal.
        #[serde(default, skip_serializing_if = "Priority::is_normal")]
        priority: Priority,
        /// Its estimated size, 1 to 5, when the delegator sets it with the task.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
        /// The models and efforts to run it on, in the order to try them, one per harness the
        /// delegator wants used. Empty leaves the choice to the router.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<ModelChoice>,
        /// Start the assignee in a fresh conversation rather than carry on the one from its last
        /// task.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    /// Accept a report on a task the agent delegated, or send the task back.
    Review {
        task: TaskId,
        verdict: Verdict,
    },
    /// End a task the agent was given. Completed work that changed the app's pages needs a
    /// recording from `record_evidence`, or `no_evidence` saying why there is none.
    Report {
        task: TaskId,
        outcome: AgentOutcome,
        summary: String,
        no_evidence: Option<String>,
        /// Optional evidence items attached atomically with this report.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<EvidenceDraft>,
        /// Each requirement of the ask, met or not, how it was checked and what shows it. Every
        /// spec item the task links must be in it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        coverage: Vec<Covered>,
    },
    /// Read the merge request of a task the caller delegated, or one under it: the diff of the
    /// reported commit against main, a page at a time, or one `file` as that commit has it. The
    /// daemon reads it from the repository.
    ReadMergeRequest {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    /// Record a short GIF of the task's work running: the daemon opens `target` in a headless
    /// browser on the builder's machine, plays `steps`, and keeps the recording in the project's
    /// files, linked to `task`.
    RecordEvidence {
        task: TaskId,
        target: Target,
        steps: Vec<Step>,
    },
    Message {
        to: Recipient,
        body: String,
        attachments: Vec<FileId>,
        in_reply_to: Option<MessageId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<crate::message::Question>,
    },
    /// Wait on the inbox: anything that reaches it ends the wait. `wait` cannot be called without
    /// a progress note. A missing deadline gets the default.
    Wait {
        deadline: Option<Timestamp>,
        /// The task the caller holds: its progress note goes here. It is never what the call
        /// observes.
        task: TaskId,
        progress: Progress,
        /// A task, message or job to report the state of, read only: it grants no access, writes
        /// nothing to the subject and sends nothing to its recipient. The wait itself is still on
        /// the inbox.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observe: Option<Subject>,
    },
    /// For the agent itself or one of its children.
    Schedule {
        when: Schedule,
        does: JobRequest,
    },
    CancelJob {
        job: JobId,
    },
    /// Write down a task nobody holds yet, under the task it belongs to, or, for the chief, at
    /// the top of the tree with the part(s) of the specs it serves.
    RaiseTask {
        title: String,
        ask: String,
        part: Option<String>,
        attachments: Vec<FileId>,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default)]
        serves: Option<SpecPart>,
        /// One or more spec sections or line items this task serves, across BRD, PRD and ADD.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_links: Vec<SpecPart>,
        /// First-class specifications this task serves, by id or by code.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_ids: Vec<SpecRef>,
        /// Codebases this task touches (empty defaults to the project's primary codebase).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codebases: Vec<CodebaseId>,
        /// Its estimated size, 1 to 5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
    },
    /// Change the size of a task the agent delegated, or raised and has not handed out yet, and
    /// say why. The builder changes it from the app or over MCP.
    SetTaskSize {
        task: TaskId,
        size: Size,
        why: String,
    },
    /// Find tasks by what they say and where they stand, with their roadmap numbers. Read-only.
    /// An empty filter matches every task, discarded ones included.
    SearchTasks {
        #[serde(flatten)]
        filter: crate::task_search::TaskFilter,
    },
    /// Read one task in full: its record, its thread and what it is linked to. By id or number.
    ReadTask {
        task: String,
    },
    /// Cancel a task, from any status before Done, and the Open or Pending tasks under it,
    /// with the reason kept in history: declined, a duplicate (naming the survivor), superseded.
    CancelTask {
        task: TaskId,
        reason: String,
    },
    /// Give a task to another agent. Its status is kept, and the new assignee takes over its
    /// branch. Its reviewer or the chief only.
    ReassignTask {
        task: TaskId,
        to: AgentId,
    },
    /// Start a Pending task assigned to you: Pending → In progress. The chief also takes up a
    /// planned task as the builder's work with it: a task at the top of the tree, or a follow-up
    /// under finished work. The chief holds it, its parts land on main as they are accepted, and
    /// its report goes to the builder.
    StartTask {
        task: TaskId,
    },
    /// Say something in the thread of a task or a specification: answer a comment there, or
    /// notify its owner, supervisor, and any `@mentioned` workers. Optionally attaches evidence
    /// items and/or requests a review (reporting the task completed) in one atomic call.
    Comment {
        on: CommentTarget,
        body: String,
        #[serde(default)]
        in_reply_to: Option<CommentId>,
        /// Workers explicitly mentioned in this comment, alerted in their inbox.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<AgentId>,
        /// Evidence items created and linked directly to this comment in one atomic call.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<EvidenceDraft>,
        /// When true on a task thread, reports the task as completed for review in the same
        /// atomic call so the task owner receives one notification with comment and evidence.
        #[serde(default, skip_serializing_if = "is_false")]
        request_review: bool,
        /// When `request_review` is true and the work changed pages without a recording, why.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        no_evidence: Option<String>,
        /// From the assignee's supervisor, on its task: also stops the assignee's running turn
        /// now, and the comment is what its next turn starts with.
        #[serde(default, skip_serializing_if = "is_false")]
        stop: bool,
    },
    /// `effort` is set when the assignee says the task needs a different effort. The daemon clamps
    /// it into the agent's range and records it as [`crate::task::TaskEvent::EffortChanged`].
    /// `spec_links`, when given, updates the spec sections or line items the task serves.
    UpdateTask {
        task: TaskId,
        progress: Progress,
        effort: Option<Effort>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_links: Option<Vec<SpecPart>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_ids: Option<Vec<SpecRef>>,
    },
    /// Read the latest revision of one of the project's specs (BRD, PRD or ADD) and its linkable
    /// headings and line items.
    ReadSpec {
        spec: SpecKind,
    },
    WriteSpec {
        spec: SpecKind,
        status: SpecStatus,
        body: String,
    },
    /// Read one of the project's files by its id: a text file as text, an image as an image.
    ReadFile {
        file: FileId,
    },
    /// The bytes are already in the file store under `hash`.
    AddFile {
        name: String,
        media_type: String,
        size: u64,
        hash: ContentHash,
    },
    SetPreview {
        url: String,
    },
    LoadSkill {
        skill: SkillRef,
    },
    /// Run a command in the agent's sandbox, owned by the sandbox so it outlives the driver.
    /// With `port`, the port its server listens on inside the sandbox, that port is made
    /// reachable on the builder's machine for as long as the process runs.
    StartProcess {
        name: ProcessName,
        command: String,
        port: Option<u16>,
    },
    StopProcess {
        name: ProcessName,
    },
    /// Write a note to the agent's own memory. `sources` are the events it was drawn from, so
    /// reflection can check the note against what happened.
    Remember {
        note: NoteName,
        body: String,
        #[serde(default)]
        sources: Vec<Seq>,
    },
    /// Read one of the agent's own notes. Each read is an event, so reflection knows what is used.
    ReadNote {
        note: NoteName,
    },
    /// Find the agent's own notes by what they say, for the ones its index has no room to list.
    SearchNotes {
        query: String,
    },
    /// Write an entry in the agent's own scratchpad, its short-term memory. `ttl_hours` is how
    /// long it counts, a week if left out.
    ScratchWrite {
        text: String,
        #[serde(default)]
        ttl_hours: Option<u32>,
    },
    /// Change an entry of the agent's own scratchpad: its text, how long it counts, or both.
    ScratchUpdate {
        entry: ScratchId,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        ttl_hours: Option<u32>,
    },
    /// Take entries out of a scratchpad: the agent's own, or a direct report's with `agent`.
    ScratchPrune {
        entries: Vec<ScratchId>,
        #[serde(default)]
        agent: Option<AgentId>,
    },
    /// Managers: copy an entry of a direct report's scratchpad into a long-term note of that
    /// report, in one step, citing where it came from. `prune` takes the entry out afterwards.
    Promote {
        agent: AgentId,
        entry: ScratchId,
        note: NoteName,
        #[serde(default)]
        prune: bool,
    },
    /// Search the project's event log, where messages, tasks and reports are the ground truth that
    /// notes sit on. Any agent may.
    SearchLog {
        query: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Search or read passages available to this run.
    Thread {
        #[serde(flatten)]
        filter: Box<crate::thread_search::Query>,
    },
    /// The CEO only. The first team needs no approval.
    FormTeam {
        leads: Vec<LeadSpec>,
    },
    /// The CEO only.
    SetEffort {
        agent: AgentId,
        range: EffortRange,
    },
    /// The CEO only.
    SetBudget {
        lead: AgentId,
        budget: Money,
    },
    /// The CEO only, for reflection: the project's log between two points.
    ReadLog {
        from: Seq,
        to: Option<Seq>,
    },
    /// The CEO only, for reflection.
    ReadMemories {
        agent: AgentId,
    },
    /// The CEO only, for reflection.
    ProposeChange(Proposal),
    /// The CEO only. The first call sets the project up: it records the name and the intent,
    /// makes the code directory, and opens the builder's task with `brief` as what is asked. A
    /// later call changes the name or the intent and nothing else, so `brief` is for the first.
    SetUpProject {
        name: String,
        intent: String,
        brief: Option<String>,
    },
    /// The CEO only. Initializes the project once it is ready: it has a name and an intent and, for
    /// an imported folder, its BRD, PRD and ADD are written. Until then no lead or worker can join
    /// the team.
    InitializeProject {},
    /// The CEO only. The integrations the builder connected, what the project is linked to, and
    /// the Homebox projects it could be linked to.
    ListIntegrations {},
    /// The CEO only. Links the project to a Homebox project, named by its name or by its
    /// repository's full name, `owner/name`, deploying to `environment` (production unless
    /// named).
    LinkProject {
        homebox_project: String,
        environment: Option<String>,
    },
    /// The CEO only. Upserts this project into Homebox (syncing Homebox's GitHub integration,
    /// adding the repository if it is not yet managed, linking it, and reading back all remote
    /// environments and app URLs). Requires `remote_repo` to be enabled first.
    UpsertHomebox {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// The CEO only. Deploys the project's main branch through Homebox. Requires `remote_repo`
    /// to be enabled first. If not yet linked to Homebox, adds and links the repository first.
    /// The daemon does it in the background, and the address (along with synced environment URLs)
    /// or why it failed reaches the agent's inbox.
    Deploy {
        environment: Option<String>,
    },
    /// Ask the builder to show a file or folder of theirs outside the project to every sandbox
    /// of the project, at the same path, with `access`, saying why. Held for the builder always;
    /// approved, it is granted.
    RequestAccess {
        path: String,
        access: crate::access::Access,
        reason: String,
        /// What the daemon found at `path` as the call arrived, filled in by the daemon over
        /// anything the agent sent, and shown to the builder with the request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found: Option<crate::access::Found>,
    },
    /// Chief or any manager. Create a new worker (manager or non-manager) under you.
    CreateWorker {
        role: String,
        charter: String,
        #[serde(default, skip_serializing_if = "is_false")]
        manager: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<EffortRange>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<Money>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_concurrency: Option<u32>,
    },
    /// List placeholder secret references available to this project (never raw values).
    ListSecrets {},
    /// Chief or any manager. Update operational (Tier 1) project settings (name, intent, preview,
    /// remote_repo). Guardrail and security settings remain builder-only.
    UpdateProjectSettings {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_repo: Option<bool>,
    },
    /// List all specification documents in the project.
    ListSpecDocs {},
    /// Read a specification document and its ordered specifications.
    ReadSpecDoc {
        doc: SpecDocId,
    },
    /// Chief only. Create or update a specification document.
    WriteSpecDoc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<SpecDocId>,
        title: String,
        #[serde(default)]
        description: String,
        status: SpecStatus,
    },
    /// Chief only. Delete a specification document and its specifications.
    DeleteSpecDoc {
        doc: SpecDocId,
    },
    /// Chief only. Create or update an individual specification inside a document.
    UpsertSpec {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<SpecId>,
        doc: SpecDocId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        title: String,
        body: String,
        category: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subcategory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        order: Option<u32>,
        status: SpecStatus,
    },
    /// Chief only. Delete an individual specification.
    DeleteSpec {
        spec: SpecId,
    },
    /// Chief only. Reorder specifications within a document.
    ReorderSpecs {
        doc: SpecDocId,
        order: Vec<SpecId>,
    },
    /// List all git codebases attached to this project.
    ListCodebases {},
    /// Managers only. Attach an additional git codebase to this project.
    AddCodebase {
        name: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<String>,
    },
    /// List all execution and deployment environments (local and Homebox remote) of this project.
    ListEnvironments {},
    /// Managers only. Register or update a local or Homebox environment for this project.
    UpsertEnvironment {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<EnvironmentId>,
        name: String,
        kind: EnvironmentKind,
        purpose: EnvironmentPurpose,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        status: EnvironmentStatus,
    },
    /// Attach first-class evidence (command log, metric, screenshot, artifact, or browser
    /// recording) to a task, naming the environment it was captured on.
    AddEvidence {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        captured_on: Option<EnvironmentId>,
        kind: EvidenceKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<FileId>,
        summary: String,
    },
    /// Classify a batch of independent text items in parallel using the daemon's connected
    /// decision model (Jev, Gemini Decision 1, or OpenAI Decisions) without consuming the
    /// worker's context window.
    ClassifyBatch {
        question: String,
        options: Vec<ClassifyOption>,
        items: Vec<String>,
    },
}

/// One labelled option in a `classify_batch` request.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClassifyOption {
    pub name: String,
    pub description: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delegatee {
    Child(AgentId),
    /// Delegating to a new worker starts it.
    NewWorker {
        role: String,
        charter: String,
        effort: Option<EffortRange>,
        /// Whether this new worker is a manager who may create workers, raise tasks, delegate, and
        /// review reports.
        #[serde(default, skip_serializing_if = "is_false")]
        manager: bool,
        /// Maximum number of concurrent tasks this worker may run in parallel (defaults to 1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_concurrency: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delegated {
    New {
        title: String,
        ask: String,
        attachments: Vec<FileId>,
        /// The task it is part of: one the delegator holds, or a planned one under it. Left out,
        /// it is the one task the delegator holds.
        #[serde(default)]
        parent: Option<TaskId>,
        /// Specific spec sections or line items this delegated task serves, across BRD, PRD and
        /// ADD.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_links: Vec<SpecPart>,
        /// First-class specifications this delegated task serves, by id or by code.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_ids: Vec<SpecRef>,
        /// Codebases this delegated task touches (empty defaults to the primary codebase).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codebases: Vec<CodebaseId>,
    },
    /// A task raised earlier as a new idea.
    Raised(TaskId),
    /// A task the delegator holds, with no tasks under it, handed on whole to one of its own
    /// agents. Its report comes back to the delegator, and once accepted the task is the
    /// delegator's again, to report to whoever gave it.
    Held(TaskId),
}

/// How an agent ends its own task. Failures the daemon reports for it are not the agent's to claim.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutcome {
    Completed,
    Failed { reason: String },
}

/// What a `wait` observes besides the inbox. Naming one reads its state for the caller, who must
/// be allowed to see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    Task(TaskId),
    Message(MessageId),
    Job(JobId),
}

/// Only the CEO may message the builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recipient {
    Agent(AgentId),
    Builder,
}

/// What an agent may schedule. The daemon's routines are not among them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRequest {
    Wake {
        agent: AgentId,
        note: String,
    },
    Delegate {
        to: AgentId,
        title: String,
        ask: String,
        effort: Effort,
    },
}

/// Reflection commits memory changes directly and presents team changes with their telemetry.
///
/// Each cites in `signals` the events of the signals that prompted it, so the builder can see why.
/// A proposal stored before signals existed cites none.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposal {
    Memory {
        change: MemoryChange,
        #[serde(default)]
        signals: Vec<Seq>,
    },
    /// A note the log shows to be wrong, rewritten. `sources` are the events that show it, which
    /// must be in the log.
    Correction {
        agent: AgentId,
        note: NoteName,
        body: String,
        sources: Vec<Seq>,
        #[serde(default)]
        signals: Vec<Seq>,
    },
    Team {
        changes: Vec<TeamChange>,
        telemetry: String,
        team_toml: String,
        #[serde(default)]
        signals: Vec<Seq>,
    },
}

impl ToolCall {
    /// A call as a model wrote it, `{ "<tool>": <arguments> }`. A model may cite events in a
    /// proposal's `signals` as text, `"123"` or `"#123"`, the form a reflection's ask shows them
    /// in; they are read as numbers here, where a model's output comes in, so a stored call holds
    /// numbers only, each cited once, in the order first cited.
    pub fn from_model(mut call: serde_json::Value) -> Result<ToolCall, String> {
        let proposal = call
            .get_mut("propose_change")
            .and_then(serde_json::Value::as_object_mut);
        for variant in proposal.into_iter().flat_map(|p| p.values_mut()) {
            let cited = variant
                .get_mut("signals")
                .and_then(serde_json::Value::as_array_mut);
            if let Some(list) = cited {
                for n in list.iter_mut() {
                    if let serde_json::Value::String(text) = n {
                        let seq: u64 = text
                            .trim()
                            .trim_start_matches('#')
                            .parse()
                            .map_err(|_| format!("{text:?} is not an event number"))?;
                        *n = serde_json::Value::from(seq);
                    }
                }
                let mut seen = std::collections::BTreeSet::new();
                list.retain(|n| seen.insert(n.to_string()));
            }
        }
        serde_json::from_value(call).map_err(|e| e.to_string())
    }
}

impl Proposal {
    /// The events of the signals it cites.
    pub fn signals(&self) -> &[Seq] {
        match self {
            Proposal::Memory { signals, .. }
            | Proposal::Correction { signals, .. }
            | Proposal::Team { signals, .. } => signals,
        }
    }
}
