//! The records a project's state holds: each domain record as it was created, its machine's current
//! state, and what the tabs show about it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::action::{Action, ActionState, Classification};
use crate::agent::AgentState;
use crate::appearance::Appearance;
use crate::capacity::Priority;
use crate::comment::ThreadEntry;
use crate::driver::{ContextFill, Driver, DriverState};
use crate::effort::Effort;
use crate::event::Seq;
use crate::evidence::EvidenceItem;
use crate::file::FileRef;
use crate::git::CommitId;
use crate::id::{
    ActionId, AgentId, DriverId, InboxItemId, MessageId, SpecId, TaskId, TrialId, WaitId,
};
use crate::inbox::{Inbox, InboxItem};
use crate::job::{Job, JobState};
use crate::memory::{NoteName, SkillRef, SkillVersion};
use crate::message::Message;
use crate::money::{Money, Usage};
use crate::party::Actor;
use crate::process::{Exposed, ProcessName};
use crate::sandbox::BuildOutput;
use crate::scratchpad::Scratchpad;
use crate::signal::Reflection;
use crate::size::{Size, SizeChange};
use crate::spec::{SpecDocument, SpecRevision, Specification};
use crate::task::{Progress, Report, Task, TaskState};
use crate::time::Timestamp;
use crate::trial::{RunScore, Trial, TrialState};
use crate::wait::Wait;

/// Money and tokens spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Spent {
    pub cost: Money,
    pub usage: Usage,
}

impl Spent {
    pub(crate) fn add(&mut self, cost: Money, usage: Usage) {
        self.cost += cost;
        self.usage += usage;
    }
}

fn default_one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

/// A member of the team. Its place in the tree, effort range and budget are in the project's
/// [`crate::team::Team`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRecord {
    pub id: AgentId,
    pub role: String,
    pub charter: String,
    pub joined: Timestamp,
    pub appearance: Appearance,
    pub state: AgentState,
    /// Which items it has been given and not yet handled.
    pub inbox: Inbox,
    /// What each unhandled item is.
    pub items: BTreeMap<InboxItemId, InboxItem>,
    /// Its wait on its inbox, when it waits. An earlier build's log can hold more than one.
    pub waits: BTreeMap<WaitId, Wait>,
    /// The tasks it has the turn on: In progress, In review with changes requested, and Pending
    /// once x100 started it on them. The last is the one it took up last.
    pub open_tasks: Vec<TaskId>,
    /// Tasks delegated to it that wait for a slot of its, in the order they were queued. The
    /// order they are promoted in is [`crate::fold::ProjectState::queue`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<TaskId>,
    /// Every driver it has had, the first one first. Lab drivers included.
    pub drivers: Vec<DriverId>,
    /// Each memory note and the commit that last wrote it.
    pub memories: BTreeMap<NoteName, CommitId>,
    /// Its short-term memory, kept apart from the notes above.
    #[serde(default, skip_serializing_if = "Scratchpad::is_empty")]
    pub scratchpad: Scratchpad,
    pub skills: Vec<LoadedSkill>,
    /// Processes running in its sandbox, which outlive its drivers.
    pub processes: BTreeMap<ProcessName, RunningProcess>,
    /// What its builds took on the disk, as last measured after one of its turns. `None` until
    /// the daemon measured it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_output: Option<BuildOutput>,
    /// What its work drivers cost. Lab runs are on the lab's line, not here.
    pub spent: Spent,
    /// Maximum number of concurrent tasks (and parallel driving agents/sandboxes) this worker
    /// may run at once. Defaults to 1.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub max_concurrency: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningProcess {
    pub command: String,
    pub started: Timestamp,
    /// Its port reachable on the builder's machine, if it was started for that.
    pub exposed: Option<Exposed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedSkill {
    pub skill: SkillRef,
    pub version: SkillVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverRecord {
    pub driver: Driver,
    /// Ended or Failed say why it stopped.
    pub state: DriverState,
    pub started: Timestamp,
    pub ended: Option<Timestamp>,
    pub turns: u32,
    pub context: Option<ContextFill>,
    pub spent: Spent,
    /// The task it acts for as its latest turn started, by [`crate::driver::acts_for`], which
    /// that turn's cost is charged to.
    #[serde(default)]
    pub task: Option<TaskId>,
}

/// A task's size with what it took, read from the fold and never stored: turns taken, send-backs
/// and the time from opening to Done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub task: TaskId,
    /// The size it has now.
    pub size: Option<Size>,
    /// The size it was first given, which a later change may have moved.
    pub first_size: Option<Size>,
    pub turns: u32,
    pub send_backs: u32,
    /// From its opening to its last becoming Done; `None` while it is not Done.
    pub time_to_done: Option<std::time::Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    /// Log position of the last task event, used for conditional edits.
    #[serde(default)]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(default)]
    pub assigned_to_builder: bool,
    pub task: Task,
    /// The assignment, its effort, and the report are in the state.
    pub state: TaskState,
    pub opened: Timestamp,
    /// Its place in the order the log opened the project's tasks, from 0. What to sort by for
    /// that order: tasks opened in the same millisecond share `opened`, and their ids are random
    /// past the millisecond.
    pub seq: usize,
    /// Its current assignee's progress note: the account a driver that takes the work over
    /// resumes from.
    pub progress: Option<Progress>,
    /// The notes of the agents above its assignee that handed it on, each its own, so a delegator's
    /// `wait` in the task does not overwrite the note of the agent doing the work. An agent's note
    /// is its task's note again when the task comes back to it.
    pub handed_notes: BTreeMap<AgentId, Progress>,
    /// Its place in the queue when capacity is short, as its delegator marked it.
    pub priority: Priority,
    /// When it was last assigned, if it ever was: among Pending tasks of one priority, x100
    /// starts the worker on the one assigned first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<Queueing>,
    /// The assignee x100 last started on it (`TaskEvent::Scheduled`). Another assignee, after a
    /// reassignment or a new assignment, has not been started on it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<AgentId>,
    /// The agent it was last reassigned from, whose branch its new assignee takes over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassigned_from: Option<AgentId>,
    /// Its estimated size from 1 to 5, as its raiser or delegator set it or as it was changed
    /// since. A task nobody sized has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// Every time its size was set or changed, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<SizeChange>,
    /// The turns its assignees took on it, counted when each turn started, handed-on work and
    /// sent-back rounds included. What the size is later set against.
    #[serde(default)]
    pub turns: u32,
    /// How many times its delegator sent it back with a note. Merge conflicts and the builder's
    /// reopening are in `returns`, not here.
    #[serde(default)]
    pub send_backs: u32,
    /// When it last became Done, so how long it took. Cleared when the builder reopens it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<Timestamp>,
    /// The note of the last time it was sent back, while changes are requested.
    pub sent_back: Option<String>,
    /// Why its last approved merge failed, while changes are requested.
    pub conflict: Option<String>,
    pub merged: Option<CommitId>,
    /// The tasks opened under it, in the order they were opened.
    pub children: Vec<TaskId>,
    /// Its comments, its recordings and its reports, in the order the log made them.
    pub thread: Vec<ThreadEntry>,
    /// How many times it came back to its assignee: sent back, or its merge failed.
    #[serde(default)]
    pub returns: u32,
    /// The effort stated when it was delegated, before any change.
    #[serde(default)]
    pub stated: Option<Effort>,
    /// What its assignee's turns on it cost. Lab runs are not counted.
    #[serde(default)]
    pub spent: Money,
    /// The latest merge action proposed for it.
    #[serde(default)]
    pub merge: Option<crate::id::ActionId>,
    /// The merge made ready for it while it is approved. A merge an earlier build did was never
    /// made ready.
    #[serde(default)]
    pub candidate: Option<Candidate>,
    /// Every commit its merges made on its delegator's branch, oldest first: a task sent back
    /// and merged again has more than one, and the writer of a line may be found through any.
    #[serde(default)]
    pub merges: Vec<CommitId>,
    /// The builder's approval of its merge while it is approved, and the candidate it speaks for.
    /// An approval an earlier build recorded holds none.
    #[serde(default)]
    pub approved: Option<Approved>,
    /// Current spec links when updated after opening via [`crate::task::TaskEvent::SpecLinksSet`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_links_override: Option<Vec<crate::spec::SpecPart>>,
    /// Reason a planned task was discarded or reported work was discarded without merging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded: Option<String>,
    /// Current first-class specification ids when updated after opening.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_ids_override: Option<Vec<SpecId>>,
}

/// When a task went into its assignee's queue: the log's place of the event, and its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Queueing {
    pub seq: Seq,
    pub at: Timestamp,
}

impl TaskRecord {
    /// What happened to this task, beside the size it was given: the read-only record routing and
    /// staffing may learn from later. Nothing reads it to decide anything yet.
    pub fn outcome(&self) -> TaskOutcome {
        TaskOutcome {
            task: self.task.id,
            size: self.size,
            first_size: self.sizes.first().map(|c| c.to),
            turns: self.turns,
            send_backs: self.send_backs,
            time_to_done: self.done_at.map(|done| done.since(self.opened)),
        }
    }

    /// The marks a task list shows after its title: what is not usual of its priority, and its
    /// size, such as `urgent, S3`. Empty for a normal task nobody sized.
    pub fn marks(&self) -> String {
        let mut marks = Vec::new();
        if !self.priority.is_normal() {
            marks.push(self.priority.name().to_owned());
        }
        if let Some(size) = self.size {
            marks.push(size.badge());
        }
        marks.join(", ")
    }

    /// All spec sections and line items this task currently serves, deduplicated in order.
    pub fn spec_links(&self) -> Vec<crate::spec::SpecPart> {
        match &self.spec_links_override {
            Some(links) => links.clone(),
            None => self.task.spec_links(),
        }
    }

    /// All first-class specification ids this task currently serves.
    pub fn spec_ids(&self) -> &[SpecId] {
        match &self.spec_ids_override {
            Some(ids) => ids.as_slice(),
            None => self.task.spec_ids.as_slice(),
        }
    }
}

/// An approval as the fold holds it: what the builder approved, and the candidate it speaks for
/// now, the one shown or one made again since that carries the same change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approved {
    pub approval: crate::review::Approval,
    pub speaks_for: CommitId,
}

/// A merge made ready: the commit landing it puts on its target, and the event that made it, so
/// only the checks run since count for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub commit: CommitId,
    pub at: crate::event::Seq,
    /// When it was made ready: from then its check holds the merge.
    pub made: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRecord {
    pub message: Message,
    pub at: Timestamp,
    /// The first message sent in reply to it.
    pub reply: Option<MessageId>,
    /// For a message of the builder's to the chief: whether the chief has read it in a turn,
    /// and handled it since.
    #[serde(default)]
    pub answer: Answer,
}

/// Where a message of the builder's stands with the chief. It is handled once the chief, after
/// reading it, replies in the chat, reports on the builder's work, or opens or takes up work, and
/// on being read if it says it needs no reply ([`crate::message::asks_nothing`]). The
/// fold derives it, so a log written before it reads the same: the daemon only judges messages a
/// turn that ends was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Not yet in a turn of the chief's, or not the builder's message to the chief.
    #[default]
    Unread,
    Read,
    Handled,
}

/// One line of the chat between the builder and the CEO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatEntry {
    pub seq: Seq,
    pub at: Timestamp,
    pub item: ChatItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatItem {
    Message(MessageId),
    /// The CEO's report on a task the builder delegated. The builder has no review step, so it
    /// stays as it was reported.
    Report {
        task: TaskId,
        report: Report,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord<D> {
    pub job: Job<D>,
    pub state: JobState,
    pub scheduled: Timestamp,
    pub fired: u32,
    pub last_fired: Option<Timestamp>,
    pub cancelled_by: Option<Actor>,
}

impl<D> JobRecord<D> {
    pub(crate) fn new(job: Job<D>, at: Timestamp) -> Self {
        let state = JobState::initial(&job.when);
        Self {
            job,
            state,
            scheduled: at,
            fired: 0,
            last_fired: None,
            cancelled_by: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub action: Action,
    pub state: ActionState,
    pub proposed: Timestamp,
    /// What it is and why it was flagged, once the gate has classified it.
    pub classification: Option<Classification>,
    pub decided: Option<Timestamp>,
    pub error: Option<String>,
}

/// The latest revision of one legacy Markdown spec. Its items' comments are in their first-class
/// records, so an item has one thread whichever way it is named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRecord {
    pub spec: SpecRevision,
    pub at: Timestamp,
}

/// A first-class specification document in folded project state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecDocRecord {
    pub doc: SpecDocument,
    pub at: Timestamp,
}

/// A first-class specification item in folded project state, with its own comment thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecItemRecord {
    pub spec: Specification,
    pub at: Timestamp,
    /// An individual spec write owns its full body; a document's summary must not replace it.
    #[serde(default)]
    pub body_curated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<ThreadEntry>,
}

/// A first-class evidence item in folded project state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceEntry {
    pub item: EvidenceItem,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecord {
    pub file: FileRef,
    pub added: Timestamp,
    /// The comments on it.
    pub thread: Vec<ThreadEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRecord {
    pub trial: Trial,
    pub state: TrialState,
    pub proposed: Timestamp,
    /// Every run of both arms, in the order they finished.
    pub runs: Vec<RunScore>,
    pub commit: Option<CommitId>,
    /// Why it was discarded or stopped.
    pub why: Option<String>,
}

/// A skill change that reached the main branch, with the trial that put it there if one did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRecord {
    pub skill: SkillRef,
    pub version: SkillVersion,
    pub commit: CommitId,
    pub trial: Option<TrialId>,
}

/// A reflection the chief was given: why it started, what it covered, and what it proposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectionRecord {
    pub reflection: Reflection,
    /// Where it started in the log.
    pub seq: Seq,
    pub at: Timestamp,
    /// The signals it covers are those after this event, the start of the reflection before it,
    /// up to its own start. `None` covers the log from its beginning.
    pub after: Option<Seq>,
    /// How many signals it covers.
    pub signals: usize,
    /// The chief's `propose_change` calls while it was open, in order.
    pub proposals: Vec<ActionId>,
}
