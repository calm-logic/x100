//! Tasks: raised and delegated work, and the report that ends each one.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::driver::Failure;
use crate::effort::Effort;
use crate::evidence::Shown;
use crate::git::CommitId;
use crate::id::{AgentId, CodebaseId, FileId, SpecId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::party::Party;
use crate::size::Size;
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
    /// The primary part of a spec it serves. Every task at the top of the tree names one, but
    /// those an earlier build opened and the daemon's reflection tasks, which serve the team
    /// rather than the product. See [`Task::spec_links`] for all linked spec parts including
    /// [`Self::also_serves`].
    #[serde(default)]
    pub serves: Option<SpecPart>,
    /// Additional spec sections or line items this task serves beyond [`Self::serves`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_serves: Vec<SpecPart>,
    /// First-class [`crate::spec::Specification`] ids this task serves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spec_ids: Vec<SpecId>,
    /// Codebases this task touches (empty defaults to the project's primary codebase).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codebases: Vec<CodebaseId>,
}

impl Task {
    /// All spec sections and line items this task was opened serving, deduplicated in order.
    pub fn spec_links(&self) -> Vec<SpecPart> {
        let mut out =
            Vec::with_capacity(usize::from(self.serves.is_some()) + self.also_serves.len());
        if let Some(first) = &self.serves {
            out.push(first.clone());
        }
        for extra in &self.also_serves {
            if !out.contains(extra) {
                out.push(extra.clone());
            }
        }
        out
    }

    /// Splits a list of spec links into the primary `serves` and `also_serves` fields,
    /// deduplicating while preserving order.
    pub fn split_links(links: Vec<SpecPart>) -> (Option<SpecPart>, Vec<SpecPart>) {
        let mut unique = Vec::with_capacity(links.len());
        for link in links {
            if !unique.contains(&link) {
                unique.push(link);
            }
        }
        let mut iter = unique.into_iter();
        let serves = iter.next();
        let also_serves = iter.collect();
        (serves, also_serves)
    }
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
            // Queued work is given out but nobody works on it yet.
            TaskState::NewIdea | TaskState::Queued(_) => Phase::Planned,
            TaskState::InProgress(_) | TaskState::InReview(..) | TaskState::Promoting(..) => {
                Phase::Active
            }
            TaskState::Done(..) | TaskState::Discarded(_) => Phase::Done,
        }
    }
}

/// A task number as it appears in the roadmap.
pub fn task_code(number: usize) -> String {
    format!("T-{number:03}")
}

/// How a task is opened: raised as a new idea, or delegated straight away, which starts it In
/// progress, or queued for an assignee whose slots are all taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Raised,
    Delegated(Assignment),
    Queued(Assignment),
}

/// Who gave the task to whom, at what effort. The assignee owns the task until it reports, and the
/// report goes back to the delegator.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Assignment {
    pub delegator: Party,
    pub assignee: AgentId,
    pub effort: Effort,
    /// The models and efforts its delegator chose to run it on, in the order to try them. Empty
    /// leaves the choice to the router.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<crate::harness::ModelChoice>,
    /// The model tier of the driver that delegated the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_tier: Option<crate::harness::Tier>,
    /// The assignment this one was handed on from: the delegator held the task itself, with no
    /// tasks under it, and gave it to one of its own agents. Once the delegator has the work, by
    /// accepting it or by discarding it, the task is back with it under this assignment, so its
    /// own report still goes to whoever gave it the task. The task machine sets it; an event
    /// never carries one, and a task stored before tasks were handed on has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_from: Option<Box<Assignment>>,
}

impl Assignment {
    pub fn new(delegator: Party, assignee: AgentId, effort: Effort) -> Assignment {
        Assignment {
            delegator,
            assignee,
            effort,
            models: Vec::new(),
            parent_tier: None,
            handed_from: None,
        }
    }

    /// This assignment and each it was handed on from, nearest first: the last is the one its
    /// first delegator made.
    pub fn chain(&self) -> impl Iterator<Item = &Assignment> {
        std::iter::successors(Some(self), |a| a.handed_from.as_deref())
    }

    /// Whether `agent` held the task and handed it on, directly or with the agent it handed it to
    /// handing it on again: the task comes back to it once the work below is accepted.
    pub fn handed_on_by(&self, agent: AgentId) -> bool {
        self.chain().skip(1).any(|a| a.assignee == agent)
    }

    /// Whether `party` delegated the task, now or before it was handed on below it. Its report
    /// comes to `party` once the task is back with the agent `party` gave it to.
    pub fn delegated_by(&self, party: Party) -> bool {
        self.chain().any(|a| a.delegator == party)
    }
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
    /// Close the task without merging its branch (for example, a losing strategy in a parallel
    /// swarm run).
    Discard {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    /// Closed without its work being taken. A manager closed it while it was planned, and it holds
    /// nothing; or its delegator discarded its report at review, and it keeps the assignment and
    /// the report, so its history, evidence and thread still show who did what. The reason stays
    /// in the log either way. It is finished, as Done is, and never counted as done.
    Discarded(Option<(Assignment, Report)>),
    NewIdea,
    /// Delegated to a worker that runs as many tasks as it may at once. Nothing is delivered and
    /// no branch is made until it is promoted, when a slot of the worker's frees.
    Queued(Assignment),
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
            Opening::Queued(a) => TaskState::Queued(a.clone()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            TaskState::NewIdea => "NewIdea",
            TaskState::Discarded(_) => "Discarded",
            TaskState::Queued(_) => "Queued",
            TaskState::InProgress(_) => "InProgress",
            TaskState::InReview(..) => "InReview",
            TaskState::Promoting(..) => "Promoting",
            TaskState::Done(..) => "Done",
        }
    }

    pub fn assignment(&self) -> Option<&Assignment> {
        match self {
            TaskState::NewIdea | TaskState::Discarded(None) => None,
            TaskState::Discarded(Some((a, _)))
            | TaskState::Queued(a)
            | TaskState::InProgress(a)
            | TaskState::InReview(a, _)
            | TaskState::Promoting(a, _)
            | TaskState::Done(a, _) => Some(a),
        }
    }

    /// The report it ended with or waits on review with, once it has one.
    pub fn report(&self) -> Option<&Report> {
        match self {
            TaskState::InReview(_, r)
            | TaskState::Promoting(_, r)
            | TaskState::Done(_, r)
            | TaskState::Discarded(Some((_, r))) => Some(r),
            TaskState::NewIdea
            | TaskState::Discarded(None)
            | TaskState::Queued(_)
            | TaskState::InProgress(_) => None,
        }
    }

    /// Whether it is over: Done or Discarded. Nothing more happens to it but a reopening.
    pub fn is_finished(&self) -> bool {
        matches!(self, TaskState::Done(..) | TaskState::Discarded(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvent {
    /// A planned task was closed before anyone took it up.
    Discarded {
        reason: String,
    },
    Delegated(Assignment),
    /// Delegated, or handed on, to a worker with no slot free: it waits in that worker's queue.
    Queued(Assignment),
    /// A slot of its assignee's freed and it was the next in the queue: it is In progress now.
    Promoted,
    ProgressNoted(Progress),
    EffortChanged(Effort),
    /// Its delegator marked its place in the queue when capacity is short.
    PrioritySet(Priority),
    /// Its size was set or changed, by the actor of the event, for the reason given. Set when a
    /// task is raised or delegated, and changeable after by its delegator or the builder.
    SizeSet {
        size: Size,
        why: String,
    },
    /// The spec sections or line items this task serves were updated (for example, once project
    /// specs were drafted or revised with specific line items).
    SpecLinksSet(Vec<SpecPart>),
    /// First-class specification ids this task serves were updated.
    SpecIdsSet(Vec<SpecId>),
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
            TaskEvent::Queued(_) => "Queued",
            TaskEvent::Promoted => "Promoted",
            TaskEvent::Discarded { .. } => "Discarded",
            TaskEvent::ProgressNoted(_) => "ProgressNoted",
            TaskEvent::EffortChanged(_) => "EffortChanged",
            TaskEvent::PrioritySet(_) => "PrioritySet",
            TaskEvent::SizeSet { .. } => "SizeSet",
            TaskEvent::SpecLinksSet(_) => "SpecLinksSet",
            TaskEvent::SpecIdsSet(_) => "SpecIdsSet",
            TaskEvent::Reported(_) => "Reported",
            TaskEvent::Reviewed(Verdict::Accept) => "Reviewed(Accept)",
            TaskEvent::Reviewed(Verdict::SendBack { .. }) => "Reviewed(SendBack)",
            TaskEvent::Reviewed(Verdict::Discard { .. }) => "Reviewed(Discard)",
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
///
/// New idea → Discarded when a manager closes the planned task with a reason. In review →
/// Discarded when its delegator discards the report: nothing is merged, and the task keeps its
/// assignment and report.
///
/// New idea → Queued instead of In progress when it is delegated to a worker with no slot free,
/// and Queued → In progress when it is promoted. A queued task is discarded as a planned one is;
/// one that was handed on goes back to the agent that handed it.
///
/// In progress → In progress when its assignee hands it on to one of its own agents, delegating it
/// again: the new assignment keeps the old one in [`Assignment::handed_from`]. A handed task's
/// merge, or its discard, ends that assignment and not the task: it is In progress again under the
/// one it was handed on from, with the agent that handed it.
pub fn next(state: &TaskState, event: &TaskEvent) -> Result<TaskState, Rejected> {
    use TaskEvent as E;
    use TaskState as S;
    // What the delegator having the work ends: the task, as `closed` says, or the assignment it was
    // handed on under.
    let ended = |a: &Assignment, r: &Report, closed: fn(Assignment, Report) -> TaskState| match &a
        .handed_from
    {
        Some(from) => S::InProgress((**from).clone()),
        None => closed(a.clone(), r.clone()),
    };
    let next = match (state, event) {
        (S::NewIdea, E::Discarded { .. }) => Some(S::Discarded(None)),
        (S::NewIdea, E::Delegated(a)) => Some(S::InProgress(Assignment {
            handed_from: None,
            ..a.clone()
        })),
        (S::InProgress(a), E::Delegated(b)) if b.delegator == Party::Agent(a.assignee) => {
            Some(S::InProgress(Assignment {
                handed_from: Some(Box::new(a.clone())),
                ..b.clone()
            }))
        }
        (S::NewIdea, E::Queued(a)) => Some(S::Queued(Assignment {
            handed_from: None,
            ..a.clone()
        })),
        (S::InProgress(a), E::Queued(b)) if b.delegator == Party::Agent(a.assignee) => {
            Some(S::Queued(Assignment {
                handed_from: Some(Box::new(a.clone())),
                ..b.clone()
            }))
        }
        (S::Queued(a), E::Promoted) => Some(S::InProgress(a.clone())),
        (S::Queued(a), E::Discarded { .. }) => Some(match &a.handed_from {
            Some(from) => S::InProgress((**from).clone()),
            None => S::Discarded(None),
        }),
        (
            S::Queued(a),
            E::PrioritySet(_) | E::SizeSet { .. } | E::SpecLinksSet(_) | E::SpecIdsSet(_),
        ) => Some(S::Queued(a.clone())),
        (S::Queued(a), E::EffortChanged(effort)) => Some(S::Queued(Assignment {
            effort: *effort,
            ..a.clone()
        })),
        (S::NewIdea, E::SpecLinksSet(_) | E::SpecIdsSet(_) | E::SizeSet { .. }) => Some(S::NewIdea),
        // A size is an estimate of work still to do, so it changes until the work is merged.
        (S::InReview(a, r), E::SizeSet { .. }) => Some(S::InReview(a.clone(), r.clone())),
        (S::Promoting(a, r), E::SizeSet { .. }) => Some(S::Promoting(a.clone(), r.clone())),
        (
            S::InProgress(a),
            E::ProgressNoted(_)
            | E::PrioritySet(_)
            | E::SizeSet { .. }
            | E::SpecLinksSet(_)
            | E::SpecIdsSet(_),
        ) => Some(S::InProgress(a.clone())),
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
        (S::InReview(a, r), E::Reviewed(Verdict::Discard { .. })) => {
            Some(ended(a, r, |a, r| S::Discarded(Some((a, r)))))
        }
        (S::Promoting(a, r), E::Merged { .. }) => Some(ended(a, r, S::Done)),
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
