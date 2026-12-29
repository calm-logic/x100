use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment;
use crate::effort::Effort;
use crate::environment::{EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use crate::event::Seq;
use crate::evidence::{EvidenceDraft, EvidenceKind, Step, Target};
use crate::file::ContentHash;
use crate::harness::ModelChoice;
use crate::id::{
    ActionId, AgentId, CodebaseId, CommentId, EnvironmentId, FileId, JobId, MessageId, RunId,
    TaskId,
};
use crate::job::Schedule;
use crate::process::ProcessName;
use crate::size::Size;
use crate::skill::{SkillChange, SkillName};
use crate::spec::SpecLink;
use crate::task::{Covered, Progress, Verdict};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCall {
    Delegate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reuse: Option<RunId>,
        task: Delegated,
        effort: Effort,
        #[serde(default, skip_serializing_if = "Priority::is_normal")]
        priority: Priority,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        image_generation: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<ModelChoice>,
    },
    Review {
        task: TaskId,
        verdict: Verdict,
    },
    CannotSee {
        task: TaskId,
        what: String,
    },
    Report {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        post: Option<Box<TaskPost>>,
        task: TaskId,
        outcome: AgentOutcome,
        summary: String,
        no_evidence: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<EvidenceDraft>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        coverage: Vec<Covered>,
    },
    Land {
        title: String,
        summary: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<TaskId>,
    },
    ReadMergeRequest {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    RecordEvidence {
        task: TaskId,
        target: Target,
        steps: Vec<Step>,
    },
    Message {
        to: Recipient,
        body: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<MessageId>,
    },
    Wait {
        deadline: Option<Timestamp>,
        task: TaskId,
        progress: Progress,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observe: Option<Subject>,
    },
    Schedule {
        when: Schedule,
        does: JobRequest,
    },
    CancelJob {
        job: JobId,
    },
    Task(TaskOp),
    Ask {
        text: String,
        header: String,
        options: Vec<crate::message::Choice>,
    },
    StartThread {
        title: String,
        body: String,
    },
    Comment {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        contains_evidence: bool,
        on: comment::Target,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<CommentId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<AgentId>,
    },
    ReadFile {
        file: FileId,
    },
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
        name: SkillName,
    },
    StartProcess {
        name: ProcessName,
        command: String,
        port: Option<u16>,
    },
    StopProcess {
        name: ProcessName,
    },
    SearchLog {
        query: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    Thread {
        #[serde(flatten)]
        filter: Box<crate::thread_search::Query>,
    },
    ReadLog {
        from: Seq,
        to: Option<Seq>,
    },
    ProposeChange(Proposal),
    ListIntegrations {},
    LinkProject {
        homebox_project: String,
        environment: Option<String>,
    },
    UpsertHomebox {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    Deploy {
        environment: Option<String>,
    },
    RequestAccess {
        path: String,
        access: crate::access::Access,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found: Option<crate::access::Found>,
    },
    ListSecrets {},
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
    ListCodebases {},
    AddCodebase {
        name: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<String>,
    },
    ListEnvironments {},
    Environments {},
    OtherAgents {},
    EnvHttp(Box<crate::environment::http::HttpInput>),
    RemoteRun(Box<crate::environment::remote::RemoteInput>),
    RemoteStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<ActionId>,
    },
    RemoteStop {
        operation: ActionId,
    },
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
    AddEvidence {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        captured_on: Option<EnvironmentId>,
        kind: EvidenceKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<FileId>,
        summary: String,
    },
    ClassifyBatch {
        question: String,
        options: Vec<ClassifyOption>,
        items: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOp {
    Raise {
        title: String,
        ask: String,
        part: Option<String>,
        attachments: Vec<FileId>,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        specs: Vec<SpecLink>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codebases: Vec<CodebaseId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
    },
    Read {
        task: String,
    },
    Search(crate::task_search::TaskFilter),
    Update {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<Progress>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        specs: Option<Vec<SpecLink>>,
    },
    Cancel {
        task: TaskId,
        reason: String,
    },
    Size {
        task: TaskId,
        size: Size,
        why: String,
    },
}

impl TaskOp {
    pub fn name(&self) -> &'static str {
        match self {
            TaskOp::Raise { .. } => "raise",
            TaskOp::Read { .. } => "read",
            TaskOp::Search(_) => "search",
            TaskOp::Update { .. } => "update",
            TaskOp::Cancel { .. } => "cancel",
            TaskOp::Size { .. } => "size",
        }
    }

    pub fn reads_only(&self) -> bool {
        matches!(self, TaskOp::Read { .. } | TaskOp::Search(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClassifyOption {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delegated {
    New {
        title: String,
        ask: String,
        attachments: Vec<FileId>,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        specs: Vec<SpecLink>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codebases: Vec<CodebaseId>,
    },
    Raised(TaskId),
    Held(TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentOutcome {
    Completed,
    Failed { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    Task(TaskId),
    Message(MessageId),
    Job(JobId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recipient {
    Agent(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRequest {
    Wake {
        agent: AgentId,
        note: String,
    },
    Delegate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reuse: Option<RunId>,
        title: String,
        ask: String,
        effort: Effort,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposal {
    Skill {
        change: SkillChange,
        #[serde(default)]
        signals: Vec<Seq>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskPost {
    pub attachments: Vec<FileId>,
    pub in_reply_to: Option<CommentId>,
    pub mentions: Vec<AgentId>,
    pub contains_evidence: bool,
}

impl ToolCall {
    pub fn from_model(mut call: serde_json::Value) -> Result<ToolCall, String> {
        if let Some(input) = call.get("comment")
            && let Some(status) = input.get("status")
        {
            let ToolCall::Comment {
                on,
                text,
                attachments,
                in_reply_to,
                mentions,
                contains_evidence,
            } = serde_json::from_value(call.clone()).map_err(|e| e.to_string())?
            else {
                return Err("expected a comment".into());
            };
            let comment::Target::Task(task) = on else {
                return Err("A status change needs a task id.".into());
            };
            let outcome = match status.as_str() {
                Some("done") => AgentOutcome::Completed,
                Some("failed") => AgentOutcome::Failed {
                    reason: text.clone(),
                },
                _ => return Err("Use done or failed for status.".into()),
            };
            let coverage = match input.get("coverage") {
                Some(items) => serde_json::from_value(items.clone()).map_err(|e| e.to_string())?,
                None => Vec::new(),
            };
            return Ok(ToolCall::Report {
                task,
                outcome,
                summary: text,
                post: Some(Box::new(TaskPost {
                    attachments,
                    in_reply_to,
                    mentions,
                    contains_evidence,
                })),
                evidence: Vec::new(),
                coverage,
                no_evidence: input
                    .get("no_evidence")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            });
        }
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
    pub fn signals(&self) -> &[Seq] {
        match self {
            Proposal::Skill { signals, .. } => signals,
        }
    }
}
