use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::action::{Action, ActionState, Classification};
use crate::agent::AgentState;
use crate::appearance::Appearance;
use crate::capacity::Priority;
use crate::comment::ThreadEntry;
use crate::effort::Effort;
use crate::event::Seq;
use crate::evidence::EvidenceItem;
use crate::file::FileRef;
use crate::git::CommitId;
use crate::id::{ActionId, AgentId, InboxItemId, MessageId, SpecId, TaskId, WaitId};
use crate::inbox::{Inbox, InboxItem};
use crate::job::{Job, JobState};
use crate::message::Message;
use crate::money::{Money, Usage};
use crate::party::Actor;
use crate::process::{Exposed, ProcessName};
use crate::run::{ContextFill, Lease, LeaseGrant, LeaseState, Receipts, Run};
use crate::sandbox::BuildOutput;
use crate::signal::Reflection;
use crate::size::{Size, SizeChange};
use crate::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use crate::spec::{SpecDocument, SpecRevision, Specification};
use crate::task::{Progress, Report, Task, TaskState};
use crate::time::Timestamp;
use crate::wait::Wait;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRecord {
    pub id: AgentId,
    pub role: String,
    pub charter: String,
    pub joined: Timestamp,
    pub appearance: Appearance,
    pub state: AgentState,
    pub inbox: Inbox,
    pub items: BTreeMap<InboxItemId, InboxItem>,
    pub waits: BTreeMap<WaitId, Wait>,
    pub open_tasks: Vec<TaskId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<TaskId>,
    pub leases: Vec<Lease>,
    pub skills: Vec<LoadedSkill>,
    pub processes: BTreeMap<ProcessName, RunningProcess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_output: Option<BuildOutput>,
    pub spent: Spent,
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub max_concurrency: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningProcess {
    pub command: String,
    pub started: Timestamp,
    pub exposed: Option<Exposed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedSkill {
    pub skill: SkillName,
    pub origin: SkillOrigin,
    pub version: SkillVersion,
    pub revision: Option<CommitId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub run: Run,
    pub opened: Timestamp,
    pub closed: Option<Timestamp>,
    pub generations: u32,
    pub checkpoint: Option<CommitId>,
}

impl RunRecord {
    pub fn latest(&self) -> Option<Lease> {
        (self.generations > 0).then_some(Lease {
            run: self.run.id,
            generation: self.generations,
        })
    }

    pub fn is_open(&self) -> bool {
        self.closed.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseRecord {
    pub lease: Lease,
    pub run: Run,
    pub grant: LeaseGrant,
    pub state: LeaseState,
    pub receipts: Receipts,
    pub session: Option<String>,
    pub started: Timestamp,
    pub ended: Option<Timestamp>,
    pub turns: u32,
    pub context: Option<ContextFill>,
    pub spent: Spent,
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub task: TaskId,
    pub size: Option<Size>,
    pub first_size: Option<Size>,
    pub turns: u32,
    pub send_backs: u32,
    pub time_to_done: Option<std::time::Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    #[serde(default)]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(default)]
    pub assigned_to_builder: bool,
    pub task: Task,
    pub state: TaskState,
    pub opened: Timestamp,
    pub seq: usize,
    pub progress: Option<Progress>,
    pub handed_notes: BTreeMap<AgentId, Progress>,
    pub priority: Priority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<Queueing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassigned_from: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<SizeChange>,
    #[serde(default)]
    pub turns: u32,
    #[serde(default)]
    pub send_backs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<Timestamp>,
    pub sent_back: Option<String>,
    pub conflict: Option<String>,
    pub merged: Option<CommitId>,
    pub children: Vec<TaskId>,
    pub thread: Vec<ThreadEntry>,
    #[serde(default)]
    pub returns: u32,
    #[serde(default)]
    pub stated: Option<Effort>,
    #[serde(default)]
    pub spent: Money,
    #[serde(default)]
    pub merge: Option<crate::id::ActionId>,
    #[serde(default)]
    pub candidate: Option<Candidate>,
    #[serde(default)]
    pub merges: Vec<CommitId>,
    #[serde(default)]
    pub approved: Option<Approved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_links_override: Option<Vec<crate::spec::SpecPart>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_ids_override: Option<Vec<SpecId>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Queueing {
    pub seq: Seq,
    pub at: Timestamp,
}

impl TaskRecord {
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

    pub fn spec_links(&self) -> Vec<crate::spec::SpecPart> {
        match &self.spec_links_override {
            Some(links) => links.clone(),
            None => self.task.spec_links(),
        }
    }

    pub fn spec_ids(&self) -> &[SpecId] {
        match &self.spec_ids_override {
            Some(ids) => ids.as_slice(),
            None => self.task.spec_ids.as_slice(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approved {
    pub approval: crate::review::Approval,
    pub speaks_for: CommitId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub commit: CommitId,
    pub at: crate::event::Seq,
    pub made: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRecord {
    pub message: Message,
    pub at: Timestamp,
    pub reply: Option<MessageId>,
    #[serde(default)]
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    #[default]
    Unread,
    Read,
    Handled,
}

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
    Report { task: TaskId, report: Report },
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
    pub classification: Option<Classification>,
    pub decided: Option<Timestamp>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRecord {
    pub spec: SpecRevision,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecDocRecord {
    pub doc: SpecDocument,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecItemRecord {
    pub spec: Specification,
    pub at: Timestamp,
    #[serde(default)]
    pub body_curated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<ThreadEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceEntry {
    pub item: EvidenceItem,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecord {
    pub file: FileRef,
    pub added: Timestamp,
    pub thread: Vec<ThreadEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRecord {
    pub scope: SkillScope,
    pub skill: SkillName,
    pub version: SkillVersion,
    pub commit: CommitId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectionRecord {
    pub reflection: Reflection,
    pub seq: Seq,
    pub at: Timestamp,
    pub after: Option<Seq>,
    pub signals: usize,
    pub proposals: Vec<ActionId>,
}
