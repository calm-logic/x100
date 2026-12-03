//! Tasks: raised and delegated work, and the report that ends each one.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::driver::Failure;
use crate::effort::Effort;
use crate::evidence::Shown;
use crate::git::CommitId;
use crate::id::{AgentId, CodebaseId, EvidenceId, FileId, SpecId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::party::Party;
use crate::review::ChangeSummary;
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
            // Pending work is given out but nobody works on it yet.
            TaskState::Open | TaskState::Pending(_) => Phase::Planned,
            TaskState::InProgress(_) | TaskState::InReview(..) => Phase::Active,
            TaskState::PersonDone { .. } | TaskState::Done(..) | TaskState::Cancelled(..) => {
                Phase::Done
            }
        }
    }
}

/// A task number as it appears in the roadmap.
pub fn task_code(number: usize) -> String {
    format!("T-{number:03}")
}

/// How a task is opened: raised Open with nobody on it, or assigned, which makes it Pending until
/// its assignee starts it. Work the builder gives the chief is In progress at once
/// ([`Assignment::starts_at_once`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Raised,
    Delegated(Assignment),
}

/// Who gave the task to whom, at what effort. The assignee does the work; its delegator, who
/// assigned it, is its reviewer: the report goes back to it, and it merges or sends back. Who
/// created the task is [`Task::raised_by`], which may be neither.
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
    /// The delegator asked for the task to start in a fresh conversation. Without it, an
    /// assignee whose driver sits warm on its last task carries that conversation on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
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
            fresh: false,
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

    /// Whether the assignee is on it from the first, with no Pending: the builder's work, which
    /// the chief takes up as it is given (its tasks, reflections and rounds).
    pub fn starts_at_once(&self) -> bool {
        self.delegator == Party::Builder
    }

    /// Who reviews the task's merge request: whoever assigned it.
    pub fn reviewer(&self) -> Party {
        self.delegator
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
    /// What the worker says each requirement of the ask came to. A report stored before coverage
    /// existed reads as giving none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<Covered>,
    /// The merge request as the daemon read it from the repository once the report's commit was
    /// made: none for a failed report, a report the daemon made, or one stored before. Boxed, as
    /// most reports in memory are read for their summary alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Box<ChangeSummary>>,
}

/// One requirement of a task's ask as its worker checked it: an item of the ask in the worker's
/// words, or a spec item the task links, named in `spec`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Covered {
    pub requirement: String,
    /// The spec item it is, as the task names it (`PRD-3`, `PRD: Export > Tables`) or a `spc_`
    /// id: every one the task links must be in the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    pub met: bool,
    /// How it was checked, with what inputs.
    pub how: String,
    /// Evidence items (`evi_...`) that show it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceId>,
    /// A command run to check it and what it gave, where no evidence item holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran: Option<Ran>,
}

impl Covered {
    /// Whether anything shows it, beyond the worker's word.
    pub fn shown(&self) -> bool {
        !self.evidence.is_empty() || self.ran.is_some()
    }

    /// The entry in a line, as its reviewer and the builder read it.
    pub fn line(&self) -> String {
        let spec = self
            .spec
            .as_deref()
            .map_or(String::new(), |s| format!(" ({s})"));
        let mut shows: Vec<String> = self.evidence.iter().map(ToString::to_string).collect();
        if let Some(ran) = &self.ran {
            shows.push(format!("ran `{}`: {}", ran.command, ran.result));
        }
        let shows = if shows.is_empty() {
            "no evidence".to_owned()
        } else {
            shows.join("; ")
        };
        format!(
            "{}: {}{spec}. Checked: {}. Shown by: {shows}.",
            if self.met { "met" } else { "NOT MET" },
            self.requirement.trim_end_matches('.'),
            self.how.trim_end_matches('.'),
        )
    }
}

impl Report {
    /// Its coverage, the requirements not met first, as a reviewer is to read them.
    pub fn coverage_unmet_first(&self) -> impl Iterator<Item = &Covered> {
        let unmet = self.coverage.iter().filter(|c| !c.met);
        unmet.chain(self.coverage.iter().filter(|c| c.met))
    }

    /// Its coverage's heading: how many requirements it names and how many are not met.
    pub fn coverage_heading(&self) -> Option<String> {
        let all = self.coverage.len();
        let unmet = self.coverage.iter().filter(|c| !c.met).count();
        match (all, unmet) {
            (0, _) => None,
            (n, 0) => Some(format!("Coverage, all {n} met:")),
            (n, u) => Some(format!("Coverage, {u} of {n} NOT MET:")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Ran {
    pub command: String,
    pub result: String,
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
    /// Approve: x100 squash-merges the branch once the check passes, and the task is Done.
    Accept,
    /// Request changes. The task stays In review, the worker's turn. `effort` is set when the
    /// delegator asks for more. The daemon clamps it into the assignee's range and records it as
    /// [`TaskEvent::EffortChanged`].
    SendBack {
        note: String,
        effort: Option<Effort>,
    },
    /// Close the task without merging its branch: it is Cancelled (for example, a losing
    /// strategy in a parallel swarm run, or a duplicate).
    Discard { reason: String },
}

/// Why changes were requested on a task In review: the worker's turn either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangesBy {
    /// Its reviewer sent it back with a note.
    Reviewer,
    /// The builder sent back the held merge.
    Builder,
    /// x100: the check failed on the merge.
    Check,
    /// x100: the branch conflicts with main.
    Conflict,
    /// x100: main moved under a merge that was ready, and it no longer goes on.
    Rebase,
}

impl ChangesBy {
    pub fn words(self) -> &'static str {
        match self {
            ChangesBy::Reviewer => "changes requested",
            ChangesBy::Builder => "changes requested by the builder",
            ChangesBy::Check => "check failed",
            ChangesBy::Conflict => "conflict",
            ChangesBy::Rebase => "needs rebase",
        }
    }
}

/// Where a merge request stands, beside the In review status, as a GitHub pull request's review
/// state does. Whose turn it is follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    /// The worker asked for review: its report opened the merge request, or a later one asked
    /// again. The reviewer's turn.
    Requested,
    /// The reviewer, the builder or x100 sent it back. The worker's turn.
    ChangesRequested(ChangesBy),
    /// The reviewer accepted: x100 squash-merges it once the check passes, then it is Done.
    Approved,
}

impl ReviewState {
    pub fn words(self) -> &'static str {
        match self {
            ReviewState::Requested => "review requested",
            ReviewState::ChangesRequested(by) => by.words(),
            ReviewState::Approved => "approved",
        }
    }

    /// Whether the worker has the next move.
    pub fn workers_turn(self) -> bool {
        matches!(self, ReviewState::ChangesRequested(_))
    }
}

/// A task's status. Statuses only move forward: Open → Pending → In progress → In review → Done,
/// and Cancelled from any of them. Review rounds stay In review, told apart by [`ReviewState`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    PersonDone {
        commit: CommitId,
        note: Option<String>,
    },
    /// Closed without its work being taken, for the reason in the log. It keeps the assignment
    /// it had and the report it was cancelled at review with, so its history, evidence and
    /// thread still show who did what. It is finished, as Done is, and never counted as done.
    Cancelled(Option<Assignment>, Option<Report>),
    /// Created, and nobody is assigned.
    Open,
    /// Assigned, and its assignee has not started it. x100 starts the worker when it has room;
    /// the worker starts it with `start`. Nothing is delivered and no branch is made until then.
    Pending(Assignment),
    /// Its assignee started it.
    InProgress(Assignment),
    /// Its assignee asked for review: its merge request is open.
    InReview(Assignment, Report, ReviewState),
    /// Merged into main, or closed with nothing to merge.
    Done(Assignment, Report),
}

impl TaskState {
    pub fn initial(opening: &Opening) -> TaskState {
        match opening {
            Opening::Raised => TaskState::Open,
            Opening::Delegated(a) if a.starts_at_once() => TaskState::InProgress(a.clone()),
            Opening::Delegated(a) => TaskState::Pending(a.clone()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            TaskState::Open => "Open",
            TaskState::Cancelled(..) => "Cancelled",
            TaskState::Pending(_) => "Pending",
            TaskState::InProgress(_) => "InProgress",
            TaskState::InReview(..) => "InReview",
            TaskState::PersonDone { .. } | TaskState::Done(..) => "Done",
        }
    }

    pub fn assignment(&self) -> Option<&Assignment> {
        match self {
            TaskState::PersonDone { .. } | TaskState::Open | TaskState::Cancelled(None, _) => None,
            TaskState::Cancelled(Some(a), _)
            | TaskState::Pending(a)
            | TaskState::InProgress(a)
            | TaskState::InReview(a, ..)
            | TaskState::Done(a, _) => Some(a),
        }
    }

    /// The report it ended with or waits on review with, once it has one.
    pub fn report(&self) -> Option<&Report> {
        match self {
            TaskState::InReview(_, r, _) | TaskState::Done(_, r) => Some(r),
            TaskState::Cancelled(_, r) => r.as_ref(),
            TaskState::PersonDone { .. }
            | TaskState::Open
            | TaskState::Pending(_)
            | TaskState::InProgress(_) => None,
        }
    }

    /// Where its merge request stands, while it is In review.
    pub fn review(&self) -> Option<ReviewState> {
        match self {
            TaskState::InReview(_, _, r) => Some(*r),
            _ => None,
        }
    }

    /// Whether its reviewer approved it and x100 is merging it.
    pub fn approved(&self) -> bool {
        self.review() == Some(ReviewState::Approved)
    }

    /// The agent whose turn it is to work on it: its assignee while it is In progress, or In
    /// review with changes requested. `None` while it waits on anyone else, or is over.
    pub fn worked_by(&self) -> Option<AgentId> {
        match self {
            TaskState::InProgress(a) => Some(a.assignee),
            TaskState::InReview(a, _, r) if r.workers_turn() => Some(a.assignee),
            _ => None,
        }
    }

    /// Whether it is over: Done or Cancelled. Nothing more happens to it but a reopening.
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            TaskState::PersonDone { .. } | TaskState::Done(..) | TaskState::Cancelled(..)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvent {
    BuilderCompleted {
        commit: CommitId,
        note: Option<String>,
    },
    BuilderReopened,
    /// Closed for the reason given, from any status before Done: declined, a duplicate (naming
    /// the survivor), superseded. A cancel at review is [`Verdict::Discard`].
    Cancelled {
        reason: String,
    },
    /// Assigned, or handed on by its assignee to one of its own agents: it is Pending.
    Delegated(Assignment),
    /// Its assignee started it: Pending → In progress.
    Started,
    /// x100 started its assignee on it: it had room, and this was the oldest Pending task, or the
    /// task was given to a new assignee. The status does not change.
    Scheduled,
    /// Given to another agent, by its reviewer or the chief. The status does not change, and the
    /// new assignee takes over its branch.
    Reassigned {
        assignee: AgentId,
    },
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
    /// The worker asked for review: the first opens its merge request, each later one asks again.
    Reported(Report),
    Reviewed(Verdict),
    Merged {
        commit: CommitId,
    },
    /// The approved merge did not land: changes are requested of the worker, for `by`.
    MergeFailed {
        conflict: String,
        by: ChangesBy,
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
            TaskEvent::BuilderCompleted { .. } => "Completed",
            TaskEvent::BuilderReopened => "Reopened",
            TaskEvent::Delegated(_) => "Delegated",
            TaskEvent::Started => "Started",
            TaskEvent::Scheduled => "Scheduled",
            TaskEvent::Reassigned { .. } => "Reassigned",
            TaskEvent::Cancelled { .. } => "Cancelled",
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

/// The task machine. Statuses only move forward: Open → Pending → In progress → In review → Done,
/// and Cancelled from any status before Done.
///
/// Open → Pending when it is assigned (`Delegated`), or In progress at once when the builder gives
/// it to the chief. Pending → In progress when its assignee
/// starts it: `Started`, or the first work it records on it, a progress note, a report or a hand
/// on, which is the assignee starting it just the same. In progress → In review when the worker
/// reports, a failed report included: review requested.
///
/// In review stays In review through every round. The reviewer's send back is changes
/// requested; the worker's next report asks for review again; the reviewer's accept is approved,
/// and x100 merges it: Merged makes it Done, and a merge that failed (the check, a conflict, main
/// moving, the builder) is changes requested again. In review → Done when it is closed, for a
/// reflection, which has nothing to merge. Done → In progress only when the builder sends back a
/// merge above it with comments on lines it wrote (`Reopened`), and so does a task cancelled at
/// review, which an earlier build ended Done.
///
/// Cancelled from Open, Pending, In progress or In review. A task cancelled keeps its assignment,
/// and its report when it had one. `Reassigned` gives it to another agent with its status kept.
///
/// In progress → Pending when its assignee hands it on to one of its own agents, delegating it
/// again: the new assignment keeps the old one in [`Assignment::handed_from`], and the agent that
/// handed it on is its reviewer. Its merge makes it Done: nobody above that reviewer reviews it
/// again (2026-12-02, after T-128 was merged three times). Its cancel ends only the hand-over:
/// it is In progress again under the assignment it was handed on from, with the agent that
/// handed it, to do itself.
pub fn next(state: &TaskState, event: &TaskEvent) -> Result<TaskState, Rejected> {
    use TaskEvent as E;
    use TaskState as S;
    // What ending an assignment does: ends the task, as `closed` says, or the hand-over it was
    // handed on under, which puts the task back In progress with the agent that handed it.
    let ended = |a: &Assignment, closed: &dyn Fn(Assignment) -> TaskState| match &a.handed_from {
        Some(from) => S::InProgress((**from).clone()),
        None => closed(a.clone()),
    };
    let handed = |a: &Assignment, b: &Assignment| Assignment {
        handed_from: Some(Box::new(a.clone())),
        ..b.clone()
    };
    let fresh = |a: &Assignment| Assignment {
        handed_from: None,
        ..a.clone()
    };
    let to = |a: &Assignment, assignee: AgentId| Assignment {
        assignee,
        ..a.clone()
    };
    let effort = |a: &Assignment, effort: Effort| Assignment {
        effort,
        ..a.clone()
    };
    let unchanged = matches!(
        event,
        E::PrioritySet(_) | E::SizeSet { .. } | E::SpecLinksSet(_) | E::SpecIdsSet(_)
    );
    let next = match (state, event) {
        (S::Open, E::BuilderCompleted { commit, note }) => Some(S::PersonDone {
            commit: commit.clone(),
            note: note.clone(),
        }),
        (S::PersonDone { .. } | S::Cancelled(None, _), E::BuilderReopened) => Some(S::Open),
        (S::Cancelled(Some(a), _), E::BuilderReopened) => Some(S::Pending(a.clone())),
        (S::Open, E::Cancelled { .. }) => Some(S::Cancelled(None, None)),
        (S::Open, E::Delegated(a)) if a.starts_at_once() => Some(S::InProgress(fresh(a))),
        (S::Open, E::Delegated(a)) => Some(S::Pending(fresh(a))),
        (
            S::Open,
            E::PrioritySet(_) | E::SpecLinksSet(_) | E::SpecIdsSet(_) | E::SizeSet { .. },
        ) => Some(S::Open),
        // Handing on is work of the assignee's on the task, so it starts a Pending one too.
        (S::Pending(a) | S::InProgress(a), E::Delegated(b))
            if b.delegator == Party::Agent(a.assignee) =>
        {
            Some(S::Pending(handed(a, b)))
        }
        (S::Pending(a), E::Started | E::ProgressNoted(_)) => Some(S::InProgress(a.clone())),
        (S::Pending(a), E::Reported(r)) => {
            Some(S::InReview(a.clone(), r.clone(), ReviewState::Requested))
        }
        (S::Pending(a), E::Scheduled) => Some(S::Pending(a.clone())),
        (S::Pending(a), E::Reassigned { assignee }) => Some(S::Pending(to(a, *assignee))),
        (S::Pending(a), E::Cancelled { .. }) => Some(ended(a, &|a| S::Cancelled(Some(a), None))),
        (S::Pending(a), _) if unchanged => Some(S::Pending(a.clone())),
        (S::Pending(a), E::EffortChanged(e)) => Some(S::Pending(effort(a, *e))),
        (S::InProgress(a), E::ProgressNoted(_) | E::Scheduled) => Some(S::InProgress(a.clone())),
        (S::InProgress(a), _) if unchanged => Some(S::InProgress(a.clone())),
        (S::InProgress(a), E::EffortChanged(e)) => Some(S::InProgress(effort(a, *e))),
        (S::InProgress(a), E::Reassigned { assignee }) => Some(S::InProgress(to(a, *assignee))),
        (S::InProgress(a), E::Reported(r)) => {
            Some(S::InReview(a.clone(), r.clone(), ReviewState::Requested))
        }
        (S::InProgress(a), E::Cancelled { .. }) => Some(ended(a, &|a| S::Cancelled(Some(a), None))),
        (S::InReview(a, r, rs), _) if unchanged => Some(S::InReview(a.clone(), r.clone(), *rs)),
        (S::InReview(a, r, rs), E::Reassigned { assignee }) => {
            Some(S::InReview(to(a, *assignee), r.clone(), *rs))
        }
        (S::InReview(a, r, rs), E::Cancelled { .. } | E::Reviewed(Verdict::Discard { .. }))
            if *rs != ReviewState::Approved =>
        {
            let r = r.clone();
            Some(ended(a, &move |a| S::Cancelled(Some(a), Some(r.clone()))))
        }
        (S::InReview(a, r, ReviewState::Requested), E::Reviewed(Verdict::Accept)) => {
            Some(S::InReview(a.clone(), r.clone(), ReviewState::Approved))
        }
        (S::InReview(a, r, ReviewState::Requested), E::Reviewed(Verdict::SendBack { .. })) => {
            Some(S::InReview(
                a.clone(),
                r.clone(),
                ReviewState::ChangesRequested(ChangesBy::Reviewer),
            ))
        }
        (S::InReview(a, r, ReviewState::Requested), E::Closed) => {
            Some(S::Done(a.clone(), r.clone()))
        }
        // The worker's turn: it works on, and its next report asks for review again.
        (S::InReview(a, r, rs @ ReviewState::ChangesRequested(_)), E::ProgressNoted(_)) => {
            Some(S::InReview(a.clone(), r.clone(), *rs))
        }
        (S::InReview(a, r, rs @ ReviewState::ChangesRequested(_)), E::EffortChanged(e)) => {
            Some(S::InReview(effort(a, *e), r.clone(), *rs))
        }
        (S::InReview(a, r, rs), E::Scheduled) => Some(S::InReview(a.clone(), r.clone(), *rs)),
        (S::InReview(a, _, ReviewState::ChangesRequested(_)), E::Reported(r)) => {
            Some(S::InReview(a.clone(), r.clone(), ReviewState::Requested))
        }
        // Whoever handed it on reviewed it: once merged it is Done, and nobody above reviews it
        // again.
        (S::InReview(a, r, ReviewState::Approved), E::Merged { .. }) => {
            Some(S::Done(a.clone(), r.clone()))
        }
        (S::InReview(a, r, ReviewState::Approved), E::MergeFailed { by, .. }) => Some(S::InReview(
            a.clone(),
            r.clone(),
            ReviewState::ChangesRequested(*by),
        )),
        (S::Done(a, _), E::Reopened { .. }) => Some(S::InProgress(a.clone())),
        // Before 2026-12-01 a report discarded at review ended the task Done, which the builder
        // could reopen; the same log folds that task Cancelled now, and reopens it the same way.
        (S::Cancelled(Some(a), Some(_)), E::Reopened { .. }) => Some(S::InProgress(a.clone())),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Task,
        state: state.name(),
        event: event.name(),
    })
}
