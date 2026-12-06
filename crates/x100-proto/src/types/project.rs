//! Methods on a project and what is in it.

use serde::{Deserialize, Serialize};
use x100_core::action::Decision;
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::effort::EffortRange;
use x100_core::event::Seq;
use x100_core::evidence::EvidenceDraft;
use x100_core::file::FileRef;
use x100_core::git::CommitId;
use x100_core::id::{
    ActionId, AgentId, CommentId, DriverId, EvidenceId, FileId, InboxItemId, JobId, MessageId,
    ProjectId, TaskId,
};
use x100_core::inbox::InboxItem;
use x100_core::memory::{NoteName, SkillRef, SkillScope, SkillVersion};
use x100_core::money::Money;
use x100_core::project::{SettingChange, Settings};
use x100_core::wait::Wait;

use x100_core::bytes::Bytes;

/// Lists the projects with the sidebar's line for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListProjects {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub project: ProjectId,
    /// The name recorded in the project log.
    pub name: Option<String>,
    /// The code directory recorded in the project log.
    pub dir: Option<String>,
    /// An agent is at work.
    pub live: bool,
    pub agents: u32,
    /// Hidden from the sidebar's active list until unarchived.
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectList {
    pub projects: Vec<ProjectSummary>,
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
    /// Defaults to the daemon's.
    pub settings: Option<Settings>,
}

/// The builder renames a project. The intent and the code directory stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameProject {
    pub project: ProjectId,
    pub name: String,
}

/// The builder archives or unarchives a project in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveProject {
    pub project: ProjectId,
    pub archived: bool,
}

/// The builder permanently deletes a project and its local x100 data. Remote infrastructure and
/// the remote GitHub repository are left untouched unless explicitly selected.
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

/// The builder sets the project's objective, changes it, or clears it with `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetObjective {
    pub project: ProjectId,
    pub objective: Option<x100_core::objective::Objective>,
}

/// The builder pauses or resumes a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseProject {
    pub project: ProjectId,
}

/// Starts or restarts the project's preview server on its main branch, using its recorded preview
/// command and port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPreview {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewStarted {
    /// The loopback URL where the builder reaches the preview server.
    pub url: String,
}

/// The builder runs the project's after-merge command now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunAfterMerge {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfterMergeRunning {
    /// The main the run is of, given to the command as `X100_COMMIT`.
    pub commit: CommitId,
}

/// Stops the project's running preview server, if one was started by `projects.start_preview`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopPreview {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeProject {
    pub project: ProjectId,
}

/// The builder stops a task or an agent, or starts stopped work again.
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

/// The builder stops everything, in every project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StopEverything {}

/// Reflect now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reflect {
    pub project: ProjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reflecting {
    /// The reflection task the builder delegated to the chief.
    pub task: TaskId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendChat {
    pub project: ProjectId,
    pub body: String,
    pub attachments: Vec<FileId>,
    /// Set when answering a question the chief asked.
    pub in_reply_to: Option<MessageId>,
    /// The builder's pick for the chief, which the project keeps for every later turn of the
    /// chief until it is changed: left out, the pick stays as it is; with neither a model nor an
    /// effort, it is set back to Auto. Its `fix_subagents` holds every other agent to its model.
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
    /// Where each path the message named with `@` leads, links resolved, in the order named: what
    /// every agent of the project can read and write from now.
    pub granted: Vec<std::path::PathBuf>,
}

/// A comment in the thread of a task (including its evidence), a spec item, or a file. Read a
/// thread from the project's folded state, which every client keeps: `ProjectState::thread`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostComment {
    pub project: ProjectId,
    /// The task's id, the spec item target (`spec:<brd|prd|add>:<item>`), or the file's id.
    pub on: Target,
    pub body: String,
    /// The comment in the same thread it answers.
    #[serde(default)]
    pub in_reply_to: Option<CommentId>,
    /// The line of the task's merge it is on, as `merges.diff` showed it.
    #[serde(default)]
    pub at: Option<x100_core::comment::LineRef>,
    /// Evidence items created and linked directly to this comment in one atomic call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPosted {
    pub comment: CommentId,
    /// Evidence items created alongside this comment, in order.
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
pub struct SetLeadBudget {
    pub project: ProjectId,
    pub lead: AgentId,
    pub budget: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetEffortRange {
    pub project: ProjectId,
    pub agent: AgentId,
    pub range: EffortRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAppearance {
    pub project: ProjectId,
    pub agent: AgentId,
    pub appearance: Appearance,
}

/// The builder reverts a change to the team, named by the event that made it, as the team's
/// history lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertTeamChange {
    pub project: ProjectId,
    pub change: x100_core::event::Seq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceDriver {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterruptTurn {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopDriver {
    pub project: ProjectId,
    pub driver: DriverId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadStartPack {
    pub project: ProjectId,
    pub driver: DriverId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPack {
    /// The pack as the driver was given it.
    pub text: String,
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
    /// Whether a turn is handling it now.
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
pub struct ListMemories {
    pub project: ProjectId,
    pub agent: AgentId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryNote {
    pub name: NoteName,
    /// The commit the agent's main branch was at when the note was read.
    pub commit: CommitId,
    /// When the note was last written.
    pub written: x100_core::time::Timestamp,
    /// The log events the note was drawn from.
    pub sources: Vec<x100_core::event::Seq>,
    /// The note's text, without its front matter.
    pub body: String,
}

/// One entry of an agent's scratchpad, its short-term memory, as it counts now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScratchNote {
    pub id: x100_core::scratchpad::ScratchId,
    pub text: String,
    pub written: x100_core::time::Timestamp,
    /// When it was last written or updated.
    pub touched: x100_core::time::Timestamp,
    /// When it stops counting; `None` for never.
    pub expires: Option<x100_core::time::Timestamp>,
    /// The log event that last wrote it, which a promoted note cites.
    pub source: x100_core::event::Seq,
}

/// An agent's memory in its two tiers, which a client shows as separate sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memories {
    /// Long-term: the curated notes, newest first.
    pub notes: Vec<MemoryNote>,
    /// Short-term: the scratchpad's entries that have not expired by the daemon's clock, newest
    /// first.
    pub scratchpad: Vec<ScratchNote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSkills {
    pub project: ProjectId,
    /// Only this scope's skills; all of them for `None`.
    pub scope: Option<SkillScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub skill: SkillRef,
    pub version: SkillVersion,
    /// When to use it, from its front matter.
    pub description: String,
    /// The skill's `SKILL.md`.
    pub body: String,
}

/// A skill, new or changed, written to the main branch as the builder. Its front matter must
/// name the skill and say when to use it; `version` is set by the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteSkill {
    pub project: ProjectId,
    pub skill: SkillRef,
    /// The whole `SKILL.md`.
    pub text: String,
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

/// A page of a task's merge, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMergeDiff {
    pub project: ProjectId,
    pub task: TaskId,
    #[serde(default)]
    pub page: usize,
}

/// The builder sends a task's merge back, with what it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendBackMerge {
    pub project: ProjectId,
    pub task: TaskId,
    #[serde(default)]
    pub note: String,
}

/// The builder approves or cancels a report that waits on its review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewReport {
    pub project: ProjectId,
    pub task: TaskId,
    pub verdict: ReportVerdict,
}

/// What the builder decides on a report it reviews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportVerdict {
    Approve,
    Cancel { reason: String },
}

/// The builder sets or changes a task's size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTaskSize {
    pub project: ProjectId,
    pub task: TaskId,
    /// From 1 to 5.
    pub size: x100_core::size::Size,
    /// Why, for the task's timeline.
    pub why: String,
}

/// The project's task throughput over a range: opened, done and discarded per hour or day, the
/// reflections closed apart, and the tasks open at each bucket's end, of the tasks the filter
/// passes at each bucket's end. See [`x100_core::task_history::throughput`] for how each is
/// counted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskThroughput {
    pub project: ProjectId,
    /// `day` when left out. `from` and `to` (not included), in milliseconds since the Unix epoch,
    /// are widened to whole buckets in UTC; left out, they are the project's first event and now.
    #[serde(flatten)]
    pub range: x100_core::task_history::throughput::Range,
    /// The Tasks view's filter; every task when left out.
    #[serde(
        default,
        skip_serializing_if = "x100_core::task_search::TaskFilter::is_empty"
    )]
    pub filter: x100_core::task_search::TaskFilter,
}

/// Tasks over time: the range back from now, the bucket size, which follows the range when left
/// out, and the filter the counted tasks pass, the Tasks view's own.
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

/// When each of a project's tasks was opened, started, reported and finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTaskTimes {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTimesList {
    pub tasks: Vec<x100_core::task_history::TaskTimes>,
    /// The daemon's time when it answered: where a timeline puts now.
    pub now: x100_core::time::Timestamp,
}

/// The builder runs a task's check once more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckAgain {
    pub project: ProjectId,
    pub task: TaskId,
}

/// Items are decoded separately so an invalid field refuses only its own item.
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

/// Items are decoded separately so an invalid field refuses only its own item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TaskEditRequest")]
pub struct UpdateTasks {
    pub project: ProjectId,
    pub items: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateSpecification {
    pub project: ProjectId,
    #[serde(flatten)]
    pub item: x100_core::builder_edit::NewSpecification,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateSpecification {
    pub project: ProjectId,
    #[serde(flatten)]
    pub item: x100_core::builder_edit::ChangeSpecification,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateSpecDocument {
    pub project: ProjectId,
    pub title: String,
    #[serde(default)]
    pub description: String,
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
}
