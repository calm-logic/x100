//! The tools the daemon serves to every driver over MCP, as calls with their arguments. Every call
//! is an [`crate::action::Action`], so the gate sees it and the log records it.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment::Target as CommentTarget;
use crate::effort::{Effort, EffortRange};
use crate::event::Seq;
use crate::evidence::{Step, Target};
use crate::file::ContentHash;
use crate::id::{AgentId, CommentId, FileId, JobId, MessageId, TaskId};
use crate::job::Schedule;
use crate::memory::{NoteName, SkillRef};
use crate::money::Money;
use crate::process::ProcessName;
use crate::spec::{SpecKind, SpecPart, SpecStatus};
use crate::task::{Progress, Verdict};
use crate::team::{LeadSpec, TeamChange};
use crate::time::Timestamp;
use crate::trial::{EvalSet, TrialChange};
use crate::wait::WaitOn;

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
    },
    /// `wait` cannot be called without a progress note. A missing deadline gets the default.
    Wait {
        on: WaitOn,
        deadline: Option<Timestamp>,
        task: TaskId,
        progress: Progress,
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
    /// the top of the tree with the part of a spec it serves.
    RaiseTask {
        title: String,
        ask: String,
        part: Option<String>,
        attachments: Vec<FileId>,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default)]
        serves: Option<SpecPart>,
    },
    /// The chief only. Take up a planned task as the builder's work: a task at the top of the
    /// tree, or a follow-up under finished work. The chief holds it, and its report goes to the
    /// builder and merges into the project's main branch.
    StartTask {
        task: TaskId,
    },
    /// Say something in the thread of a task or a file: answer a comment there, or tell its owner.
    Comment {
        on: CommentTarget,
        body: String,
        #[serde(default)]
        in_reply_to: Option<CommentId>,
    },
    /// `effort` is set when the assignee says the task needs a different effort. The daemon clamps
    /// it into the agent's range and records it as [`crate::task::TaskEvent::EffortChanged`].
    UpdateTask {
        task: TaskId,
        progress: Progress,
        effort: Option<Effort>,
    },
    WriteSpec {
        spec: SpecKind,
        status: SpecStatus,
        body: String,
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
    /// Search the project's event log, where messages, tasks and reports are the ground truth that
    /// notes sit on. Any agent may.
    SearchLog {
        query: String,
        #[serde(default)]
        limit: Option<u32>,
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
    /// The CEO only. Deploys the project's main branch through Homebox. A project not yet on
    /// GitHub is published first, added to Homebox and linked. The daemon does it in the
    /// background, and the address or why it failed reaches the agent's inbox.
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
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delegatee {
    Child(AgentId),
    /// Delegating to a new worker starts it. There is no separate tool to start a worker.
    NewWorker {
        role: String,
        charter: String,
        effort: Option<EffortRange>,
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
    },
    /// A task raised earlier as a new idea.
    Raised(TaskId),
}

/// How an agent ends its own task. Failures the daemon reports for it are not the agent's to claim.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutcome {
    Completed,
    Failed { reason: String },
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

/// What reflection proposes. A skill or memory change goes on trial when the project's "trial
/// before commit" setting is on, and is committed directly when it is off. A correction is
/// never put on trial. A team change goes to the builder as a held action, with the telemetry
/// that prompted it.
///
/// Each cites in `signals` the events of the signals that prompted it, so the builder can see why.
/// A proposal stored before signals existed cites none.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposal {
    Trial {
        change: TrialChange,
        eval: EvalSet,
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
            Proposal::Trial { signals, .. }
            | Proposal::Correction { signals, .. }
            | Proposal::Team { signals, .. } => signals,
        }
    }
}
