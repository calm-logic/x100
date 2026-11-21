//! Methods on a project and what is in it.

use serde::{Deserialize, Serialize};
use x100_core::action::Decision;
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::effort::EffortRange;
use x100_core::file::FileRef;
use x100_core::git::CommitId;
use x100_core::id::{
    ActionId, AgentId, CommentId, DriverId, FileId, InboxItemId, JobId, MessageId, ProjectId,
    TaskId,
};
use x100_core::inbox::InboxItem;
use x100_core::memory::{NoteName, SkillRef, SkillScope, SkillVersion};
use x100_core::money::Money;
use x100_core::project::{SettingChange, Settings};
use x100_core::spec::SpecPart;
use x100_core::wait::Wait;

use x100_core::bytes::Bytes;

/// Lists the projects with the sidebar's line for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListProjects {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub project: ProjectId,
    /// `None` until the chief sets the project up.
    pub name: Option<String>,
    /// The code directory, once it has one.
    pub dir: Option<String>,
    /// An agent is at work.
    pub live: bool,
    pub agents: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectList {
    pub projects: Vec<ProjectSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProject {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProject {
    /// An existing folder to start the project on, as an absolute path: its code directory from
    /// the start, where a git repository is started if it has none. Without it the project has
    /// no code until its chief sets it up.
    pub dir: Option<String>,
    /// Defaults to the daemon's.
    pub settings: Option<Settings>,
}

/// The builder renames a project its chief has set up. The intent and the code directory stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameProject {
    pub project: ProjectId,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCreated {
    pub project: ProjectId,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaiseTask {
    pub project: ProjectId,
    pub title: String,
    pub ask: String,
    pub part: Option<String>,
    pub attachments: Vec<FileId>,
    /// The task it belongs to.
    #[serde(default)]
    pub parent: Option<TaskId>,
    /// The part of a spec it serves, which a task at the top of the tree must name.
    #[serde(default)]
    pub serves: Option<SpecPart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRaised {
    pub task: TaskId,
}

/// A comment in the thread of a task or a file. Read a thread from the project's folded state,
/// which every client keeps: `ProjectState::thread`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostComment {
    pub project: ProjectId,
    /// The task's or the file's id.
    pub on: Target,
    pub body: String,
    /// The comment in the same thread it answers.
    #[serde(default)]
    pub in_reply_to: Option<CommentId>,
    /// The line of the task's merge it is on, as `merges.diff` showed it.
    #[serde(default)]
    pub at: Option<x100_core::comment::LineRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPosted {
    pub comment: CommentId,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memories {
    pub notes: Vec<MemoryNote>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTrials {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trials {
    pub trials: Vec<x100_core::fold::TrialRecord>,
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

/// The builder runs a task's check once more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckAgain {
    pub project: ProjectId,
    pub task: TaskId,
}
