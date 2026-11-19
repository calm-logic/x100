//! Tasks: raised and delegated work, and the report that ends each one.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::driver::{Failure, Incompatible};
use crate::effort::Effort;
use crate::evidence::Shown;
use crate::git::CommitId;
use crate::id::{AgentId, FileId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::party::Party;
use crate::spec::SpecPart;

/// A task as it is opened: what is asked, by whom, and where it sits in the project's tree of
/// work. Never changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    pub ask: String,
    /// The part of the product it belongs to, where the raiser said.
    pub part: Option<String>,
    pub raised_by: Party,
    pub attachments: Vec<FileId>,
    /// The task it is part of. `None` at the top of the tree, which every task an earlier build
    /// opened is, since tasks were a flat list then.
    #[serde(default)]
    pub parent: Option<TaskId>,
    /// The part of a spec it serves. Every task at the top of the tree names one, but those an
    /// earlier build opened and the daemon's reflection tasks, which serve the team rather than
    /// the product.
    #[serde(default)]
    pub serves: Option<SpecPart>,
}

/// What a task is called by its depth in the tree: the top is an epic, such as a product surface
/// or the builder's request; under it are stories, each a flow through it; anything deeper is a
/// task. Only the names are fixed: the tree may be as deep as the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Epic,
    Story,
    Task,
}

impl Level {
    /// The level at `depth`, the top being 0.
    pub fn at(depth: usize) -> Level {
        match depth {
            0 => Level::Epic,
            1 => Level::Story,
            _ => Level::Task,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Epic => "Epic",
            Level::Story => "Story",
            Level::Task => "Task",
        }
    }
}

/// Where a branch of the tree stands as a roadmap shows it: something in it is being worked on,
/// or nothing is and something is still planned, or all of it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Done,
    Planned,
    Active,
}

impl TaskState {
    /// This task's own phase, before its subtasks are counted.
    pub fn phase(&self) -> Phase {
        match self {
            TaskState::NewIdea => Phase::Planned,
            TaskState::InProgress(_) | TaskState::InReview(..) | TaskState::Promoting(..) => {
                Phase::Active
            }
            TaskState::Done(..) => Phase::Done,
        }
    }
}

/// How a task is opened: raised as a new idea, or delegated straight away, which starts it In
/// progress.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Raised,
    Delegated(Assignment),
}

/// Who gave the task to whom, at what effort. The assignee owns the task until it reports, and the
/// report goes back to the delegator.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Assignment {
    pub delegator: Party,
    pub assignee: AgentId,
    pub effort: Effort,
}

/// The driver's own short account of where the task stands. Kept current with `update_task`, and
/// required by `wait`, so a new driver can pick the task up.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Progress {
    pub note: String,
    pub done: Option<Percent>,
}

/// How a task ends: a report to its delegator.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Report {
    pub outcome: Outcome,
    pub summary: String,
    /// The recordings of the work, or why a page it changed has none. A report stored before
    /// recordings existed says nothing of them, and reads as having none.
    #[serde(default)]
    pub shown: Shown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed(TaskFailure),
}

/// Why a task failed. Only the first comes from the assignee. The daemon reports the rest on its
/// behalf, so a task ends in a report even when the assignee cannot make one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskFailure {
    /// The assignee reported that it could not do the task.
    Assignee { reason: String },
    /// Its drivers failed this many times in a row, with no turn completed between.
    DriverFailures(Vec<Failure>),
    /// No compatible driver was found before the wait for one reached its deadline.
    NoDriver(Vec<Incompatible>),
    /// It took this many turns in a row without reporting or waiting.
    NoProgress { turns: u32 },
}

/// What the delegator decides on a report, through `review`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Accept,
    /// `effort` is set when the delegator asks for more. The daemon clamps it into the assignee's
    /// range and records it as [`TaskEvent::EffortChanged`].
    SendBack {
        note: String,
        effort: Option<Effort>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    NewIdea,
    InProgress(Assignment),
    InReview(Assignment, Report),
    /// The assignee's branch is being merged into the delegator's, or the CEO's into main.
    Promoting(Assignment, Report),
    Done(Assignment, Report),
}

impl TaskState {
    pub fn initial(opening: &Opening) -> TaskState {
        match opening {
            Opening::Raised => TaskState::NewIdea,
            Opening::Delegated(a) => TaskState::InProgress(a.clone()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            TaskState::NewIdea => "NewIdea",
            TaskState::InProgress(_) => "InProgress",
            TaskState::InReview(..) => "InReview",
            TaskState::Promoting(..) => "Promoting",
            TaskState::Done(..) => "Done",
        }
    }

    pub fn assignment(&self) -> Option<&Assignment> {
        match self {
            TaskState::NewIdea => None,
            TaskState::InProgress(a)
            | TaskState::InReview(a, _)
            | TaskState::Promoting(a, _)
            | TaskState::Done(a, _) => Some(a),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvent {
    Delegated(Assignment),
    ProgressNoted(Progress),
    EffortChanged(Effort),
    /// Its delegator marked its place in the queue when capacity is short.
    PrioritySet(Priority),
    Reported(Report),
    Reviewed(Verdict),
    Merged {
        commit: CommitId,
    },
    /// The merge conflicted. The task goes back to the assignee with the conflict stated.
    MergeFailed {
        conflict: String,
    },
    /// A reflection's report ends it: it changed memory, skills or nothing, never the project's
    /// code, so there is nothing to review or merge.
    Closed,
    /// The builder sent back a merge with comments on lines this task's work wrote, so the task
    /// is open again with its assignee, and the change comes up the tree as the work did.
    Reopened {
        note: String,
    },
}

impl TaskEvent {
    pub fn name(&self) -> &'static str {
        match self {
            TaskEvent::Delegated(_) => "Delegated",
            TaskEvent::ProgressNoted(_) => "ProgressNoted",
            TaskEvent::EffortChanged(_) => "EffortChanged",
            TaskEvent::PrioritySet(_) => "PrioritySet",
            TaskEvent::Reported(_) => "Reported",
            TaskEvent::Reviewed(Verdict::Accept) => "Reviewed(Accept)",
            TaskEvent::Reviewed(Verdict::SendBack { .. }) => "Reviewed(SendBack)",
            TaskEvent::Merged { .. } => "Merged",
            TaskEvent::MergeFailed { .. } => "MergeFailed",
            TaskEvent::Closed => "Closed",
            TaskEvent::Reopened { .. } => "Reopened",
        }
    }
}

/// The task machine. New idea → In progress → In review → Promoting → Done. A report moves it to In
/// review, a failed one included. Accepting moves it to Promoting while the branch is merged, then
/// to Done. In review → In progress when sent back. Promoting → In progress when the merge fails.
/// In review → Done when it is closed, for a reflection, which has nothing to merge. Done → In
/// progress when the builder sends back a merge above it with comments on lines it wrote.
pub fn next(state: &TaskState, event: &TaskEvent) -> Result<TaskState, Rejected> {
    use TaskEvent as E;
    use TaskState as S;
    let next = match (state, event) {
        (S::NewIdea, E::Delegated(a)) => Some(S::InProgress(a.clone())),
        (S::InProgress(a), E::ProgressNoted(_) | E::PrioritySet(_)) => {
            Some(S::InProgress(a.clone()))
        }
        (S::InProgress(a), E::EffortChanged(effort)) => Some(S::InProgress(Assignment {
            effort: *effort,
            ..a.clone()
        })),
        (S::InProgress(a), E::Reported(r)) => Some(S::InReview(a.clone(), r.clone())),
        (S::InReview(a, r), E::Reviewed(Verdict::Accept)) => {
            Some(S::Promoting(a.clone(), r.clone()))
        }
        (S::InReview(a, _), E::Reviewed(Verdict::SendBack { .. })) => {
            Some(S::InProgress(a.clone()))
        }
        (S::Promoting(a, r), E::Merged { .. }) => Some(S::Done(a.clone(), r.clone())),
        (S::Promoting(a, _), E::MergeFailed { .. }) => Some(S::InProgress(a.clone())),
        (S::InReview(a, r), E::Closed) => Some(S::Done(a.clone(), r.clone())),
        (S::Done(a, _), E::Reopened { .. }) => Some(S::InProgress(a.clone())),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Task,
        state: state.name(),
        event: event.name(),
    })
}
