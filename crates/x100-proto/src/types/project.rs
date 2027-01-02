use serde::{Deserialize, Serialize};
use x100_core::action::{Decision, Risk};
use x100_core::capacity::Priority;
use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::Seq;
use x100_core::evidence::EvidenceDraft;
use x100_core::file::FileRef;
use x100_core::fold::{RunPhase, Waiting};
use x100_core::git::CommitId;
use x100_core::harness::ModelName;
use x100_core::id::{
    ActionId, AgentId, CommentId, EvidenceId, FileId, InboxItemId, JobId, MessageId, ProjectId,
    RunId, TaskId,
};
use x100_core::inbox::InboxItem;
use x100_core::message::{ChatPick, Conversation};
use x100_core::project::{SettingChange, Settings};
use x100_core::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use x100_core::task::Level;
use x100_core::task_search::TaskStatus;
use x100_core::time::Timestamp;
use x100_core::wait::Wait;

use x100_core::bytes::Bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListProjects {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub project: ProjectId,
    pub name: Option<String>,
    pub dir: Option<String>,
    pub live: bool,
    pub agents: u32,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub waiting: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<LastSaid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSaid {
    pub at: Timestamp,
    pub by_builder: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectList {
    pub projects: Vec<ProjectSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTasks {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRow {
    pub task: TaskId,
    pub number: usize,
    pub title: String,
    pub level: Level,
    pub parent: Option<TaskId>,
    pub status: TaskStatus,
    pub state: String,
    pub live: bool,
    pub priority: Priority,
    pub conversation: Option<MessageId>,
    pub assignee: Option<AgentId>,
    pub assignee_name: Option<String>,
    pub opened: Timestamp,
    pub done: Option<Timestamp>,
    pub note: Option<String>,
    pub needs_you: usize,
    pub comments: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskList {
    pub tasks: Vec<TaskRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadChatOverview {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferedModel {
    pub provider: String,
    pub provider_label: String,
    pub model: ModelName,
    pub label: String,
    pub short_label: String,
    pub efforts: Vec<Effort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatOverview {
    pub lead: AgentId,
    pub run: Option<RunId>,
    pub phase: Option<RunPhase>,
    pub pick: Option<ChatPick>,
    pub models: Vec<OfferedModel>,
    pub efforts: Vec<Effort>,
    pub conversations: Vec<Conversation>,
    pub messages: Vec<(MessageId, MessageId)>,
    pub turns: Vec<(Seq, Option<MessageId>)>,
    pub narration: Vec<(Seq, bool)>,
    pub held_back: Vec<Seq>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListWaiting {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingItem {
    pub project: ProjectId,
    pub name: Option<String>,
    pub waiting: Waiting,
    pub label: String,
    pub title: String,
    pub detail: Option<String>,
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<Risk>,
    pub asks_for_a_path: bool,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingList {
    pub waiting: Vec<WaitingItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProject {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepositoryProvider {
    GitHub,
    GitLab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectSource {
    New {
        name: String,
    },
    Local {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Repository {
        provider: RepositoryProvider,
        owner: String,
        repo: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProject {
    pub source: ProjectSource,
    pub settings: Option<Settings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameProject {
    pub project: ProjectId,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveProject {
    pub project: ProjectId,
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteProject {
    pub project: ProjectId,
    #[serde(default)]
    pub delete_remote_infra: bool,
    #[serde(default)]
    pub delete_remote_repo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCreated {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetEnvironmentHttp {
    pub project: ProjectId,
    pub environment: x100_core::id::EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<Seq>,
    pub capability: Option<x100_core::environment::http::HttpCapability>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantMachine {
    pub project: ProjectId,
    pub name: String,
    pub machine: x100_core::id::MachineId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    pub purpose: x100_core::environment::EnvironmentPurpose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineGranted {
    pub environment: x100_core::id::EnvironmentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawMachine {
    pub project: ProjectId,
    pub environment: x100_core::id::EnvironmentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconcileEnvironmentHttp {
    pub project: ProjectId,
    pub operation: ActionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeProjectSetting {
    pub project: ProjectId,
    pub change: SettingChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseProject {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPreview {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewStarted {
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunAfterMerge {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfterMergeRunning {
    pub commit: CommitId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopPreview {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeProject {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopWork {
    pub project: ProjectId,
    pub target: x100_core::control::StopTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartWorkAgain {
    pub project: ProjectId,
    pub target: x100_core::control::StopTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StopEverything {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reflect {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reflecting {
    pub task: TaskId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendChat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<x100_core::message::ChatTarget>,
    pub project: ProjectId,
    pub body: String,
    pub attachments: Vec<FileId>,
    pub in_reply_to: Option<MessageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<x100_core::message::ChatPick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeAccess {
    pub project: ProjectId,
    pub path: std::path::PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSent {
    pub message: MessageId,
    pub granted: Vec<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostComment {
    pub project: ProjectId,
    pub on: Target,
    pub body: String,
    #[serde(default)]
    pub in_reply_to: Option<CommentId>,
    #[serde(default)]
    pub at: Option<x100_core::comment::LineRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPosted {
    pub comment: CommentId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadFile {
    pub project: ProjectId,
    pub name: String,
    pub media_type: String,
    pub data: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileUploaded {
    pub file: FileRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadImagePart {
    pub project: ProjectId,
    pub name: String,
    pub size: u64,
    pub offset: u64,
    pub data: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePartTaken {
    pub file: Option<FileRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFile {
    pub project: ProjectId,
    pub file: FileId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub file: FileRef,
    pub data: Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveFile {
    pub project: ProjectId,
    pub file: FileId,
    #[serde(default)]
    pub unless_used: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelJob {
    pub project: ProjectId,
    pub job: JobId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecideAction {
    pub project: ProjectId,
    pub action: ActionId,
    pub decision: Decision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterruptTurn {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadInbox {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxEntry {
    pub id: InboxItemId,
    pub item: InboxItem,
    pub being_handled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    pub items: Vec<InboxEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadWaits {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waits {
    pub waits: Vec<Wait>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSkills {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<SkillScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSkill {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<SkillScope>,
    pub name: SkillName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub name: SkillName,
    pub origin: SkillOrigin,
    pub version: SkillVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<CommitId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<SkillOrigin>,
    #[serde(default)]
    pub shadowed: bool,
    pub description: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteSkill {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    pub scope: SkillScope,
    pub name: SkillName,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<CommitId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillWritten {
    pub version: SkillVersion,
    pub commit: CommitId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skills {
    pub skills: Vec<SkillInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMergeDiff {
    pub project: ProjectId,
    pub task: TaskId,
    #[serde(default)]
    pub page: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendBackMerge {
    pub project: ProjectId,
    pub task: TaskId,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewReport {
    pub project: ProjectId,
    pub task: TaskId,
    pub verdict: ReportVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookAgain {
    pub project: ProjectId,
    pub task: TaskId,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportVerdict {
    Approve,
    Cancel { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTaskSize {
    pub project: ProjectId,
    pub task: TaskId,
    pub size: x100_core::size::Size,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskThroughput {
    pub project: ProjectId,
    #[serde(flatten)]
    pub range: x100_core::task_history::throughput::Range,
    #[serde(
        default,
        skip_serializing_if = "x100_core::task_search::TaskFilter::is_empty"
    )]
    pub filter: x100_core::task_search::TaskFilter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTaskSeries {
    pub project: ProjectId,
    #[serde(default)]
    pub range: x100_core::task_history::Range,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_ms: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "x100_core::task_search::TaskFilter::is_empty"
    )]
    pub filter: x100_core::task_search::TaskFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTaskTimes {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTimesList {
    pub tasks: Vec<x100_core::task_history::TaskTimes>,
    pub now: x100_core::time::Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckAgain {
    pub project: ProjectId,
    pub task: TaskId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TaskEditRequest")]
pub struct CreateTasks {
    pub project: ProjectId,
    pub items: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TaskEditResult {
    Applied(x100_core::builder_edit::EditedTask),
    Refused { code: String, reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TaskEditRequest")]
pub struct UpdateTasks {
    pub project: ProjectId,
    pub items: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSpecs {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSpec {
    pub project: ProjectId,
    pub path: String,
}

impl TryFrom<TaskEditRequest> for CreateTasks {
    type Error = String;
    fn try_from(request: TaskEditRequest) -> Result<Self, String> {
        let (project, items) = request.into_items()?;
        Ok(Self { project, items })
    }
}

impl TryFrom<TaskEditRequest> for UpdateTasks {
    type Error = String;
    fn try_from(request: TaskEditRequest) -> Result<Self, String> {
        let (project, items) = request.into_items()?;
        Ok(Self { project, items })
    }
}

#[derive(Deserialize)]
struct TaskEditRequest {
    project: ProjectId,
    #[serde(flatten)]
    fields: serde_json::Map<String, serde_json::Value>,
}

impl TaskEditRequest {
    fn into_items(mut self) -> Result<(ProjectId, Vec<serde_json::Value>), String> {
        let items = match self.fields.remove("items") {
            Some(serde_json::Value::Array(items)) if self.fields.is_empty() => items,
            Some(_) => {
                return Err("items must be an array supplied without other task fields".into());
            }
            None => vec![serde_json::Value::Object(self.fields)],
        };
        Ok((self.project, items))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerAgent {
    pub project: ProjectId,
    pub agent: AgentId,
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<FileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<x100_core::message::ChatPick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditConversation {
    pub project: ProjectId,
    pub target: x100_core::message::ChatTarget,
    pub edit: x100_core::message::ConversationEdit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditedConversation {
    pub target: x100_core::message::ChatTarget,
}
