use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment::{PostTarget, ReplyId};
use crate::effort::{Effort, EffortRange};
use crate::environment::{EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use crate::event::Seq;
use crate::evidence::{EvidenceDraft, EvidenceKind, Step, Target};
use crate::file::ContentHash;
use crate::harness::ModelChoice;
use crate::id::{
    AgentId, CodebaseId, EnvironmentId, FileId, JobId, MessageId, SpecDocId, SpecId, TaskId,
};
use crate::job::Schedule;
use crate::money::Money;
use crate::process::ProcessName;
use crate::size::Size;
use crate::skill::{SkillChange, SkillName};
use crate::spec::{SpecKind, SpecPart, SpecStatus};
use crate::task::{Covered, Progress, Verdict};
use crate::team::{TeamChange, TeamLeadSpec};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpecRef(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCall {
    Delegate {
        to: Delegatee,
        task: Delegated,
        effort: Effort,
        #[serde(default, skip_serializing_if = "Priority::is_normal")]
        priority: Priority,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<ModelChoice>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    Review {
        task: TaskId,
        verdict: Verdict,
    },
    Report {
        task: TaskId,
        outcome: AgentOutcome,
        summary: String,
        no_evidence: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<EvidenceDraft>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        coverage: Vec<Covered>,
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
    RaiseTask {
        title: String,
        ask: String,
        part: Option<String>,
        attachments: Vec<FileId>,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default)]
        serves: Option<SpecPart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_links: Vec<SpecPart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_ids: Vec<SpecRef>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codebases: Vec<CodebaseId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
    },
    SetTaskSize {
        task: TaskId,
        size: Size,
        why: String,
    },
    SearchTasks {
        #[serde(flatten)]
        filter: crate::task_search::TaskFilter,
    },
    ReadTask {
        task: String,
    },
    CancelTask {
        task: TaskId,
        reason: String,
    },
    ReassignTask {
        task: TaskId,
        to: AgentId,
    },
    StartTask {
        task: TaskId,
    },
    Post {
        to: PostTarget,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<FileId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<ReplyId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<AgentId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<crate::message::Question>,
    },
    UpdateTask {
        task: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<Progress>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Effort>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_links: Option<Vec<SpecPart>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_ids: Option<Vec<SpecRef>>,
    },
    ReadSpec {
        spec: SpecKind,
    },
    WriteSpec {
        spec: SpecKind,
        status: SpecStatus,
        body: String,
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
    FormTeam {
        team_leads: Vec<TeamLeadSpec>,
    },
    SetEffort {
        agent: AgentId,
        range: EffortRange,
    },
    SetBudget {
        team_lead: AgentId,
        budget: Money,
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
    ListSpecDocs {},
    ReadSpecDoc {
        doc: SpecDocId,
    },
    WriteSpecDoc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<SpecDocId>,
        title: String,
        #[serde(default)]
        description: String,
        status: SpecStatus,
    },
    DeleteSpecDoc {
        doc: SpecDocId,
    },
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
    DeleteSpec {
        spec: SpecId,
    },
    ReorderSpecs {
        doc: SpecDocId,
        order: Vec<SpecId>,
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
    EnvHttp(Box<crate::environment::http::HttpInput>),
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
    NewWorker {
        role: String,
        charter: String,
        effort: Option<EffortRange>,
        #[serde(default, skip_serializing_if = "is_false")]
        manager: bool,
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
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_links: Vec<SpecPart>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spec_ids: Vec<SpecRef>,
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
        to: AgentId,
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
    Team {
        changes: Vec<TeamChange>,
        telemetry: String,
        team_toml: String,
        #[serde(default)]
        signals: Vec<Seq>,
    },
}

impl ToolCall {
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
    pub fn signals(&self) -> &[Seq] {
        match self {
            Proposal::Skill { signals, .. } | Proposal::Team { signals, .. } => signals,
        }
    }
}
