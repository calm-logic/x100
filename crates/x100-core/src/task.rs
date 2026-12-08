use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::effort::Effort;
use crate::evidence::Shown;
use crate::git::CommitId;
use crate::id::{AgentId, CodebaseId, EvidenceId, FileId, RunId, SpecId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::party::Party;
use crate::review::ChangeSummary;
use crate::run::Failure;
use crate::size::Size;
use crate::spec::SpecPart;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    pub ask: String,
    pub part: Option<String>,
    pub raised_by: Party,
    pub attachments: Vec<FileId>,
    #[serde(default)]
    pub parent: Option<TaskId>,
    #[serde(default)]
    pub serves: Option<SpecPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_serves: Vec<SpecPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spec_ids: Vec<SpecId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codebases: Vec<CodebaseId>,
}

impl Task {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Epic,
    Story,
    Task,
}

impl Level {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Done,
    Planned,
    Active,
}

impl TaskState {
    pub fn phase(&self) -> Phase {
        match self {
            TaskState::Open | TaskState::Pending(_) => Phase::Planned,
            TaskState::InProgress(_) | TaskState::InReview(..) => Phase::Active,
            TaskState::PersonDone { .. } | TaskState::Done(..) | TaskState::Cancelled(..) => {
                Phase::Done
            }
        }
    }
}

pub fn task_code(number: usize) -> String {
    format!("T-{number:03}")
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Raised,
    Delegated(Assignment),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Assignment {
    pub delegator: Party,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run: Option<RunId>,
    pub assignee: AgentId,
    pub effort: Effort,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<crate::harness::ModelChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_tier: Option<crate::harness::Tier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_from: Option<Box<Assignment>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

impl Assignment {
    pub fn new(delegator: Party, assignee: AgentId, effort: Effort) -> Assignment {
        Assignment {
            delegator,
            parent_run: None,
            assignee,
            effort,
            models: Vec::new(),
            parent_tier: None,
            handed_from: None,
            fresh: false,
        }
    }

    pub fn chain(&self) -> impl Iterator<Item = &Assignment> {
        std::iter::successors(Some(self), |a| a.handed_from.as_deref())
    }

    pub fn handed_on_by(&self, agent: AgentId) -> bool {
        self.chain().skip(1).any(|a| a.assignee == agent)
    }

    pub fn starts_at_once(&self) -> bool {
        self.delegator == Party::Builder
    }

    pub fn reviewer(&self) -> Party {
        self.delegator
    }

    pub fn delegated_by(&self, party: Party) -> bool {
        self.chain().any(|a| a.delegator == party)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Progress {
    pub note: String,
    pub done: Option<Percent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Report {
    pub outcome: Outcome,
    pub summary: String,
    pub shown: Shown,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<Covered>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Box<ChangeSummary>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Covered {
    pub requirement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    pub met: bool,
    pub how: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran: Option<Ran>,
}

impl Covered {
    pub fn shown(&self) -> bool {
        !self.evidence.is_empty() || self.ran.is_some()
    }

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
    pub fn coverage_unmet_first(&self) -> impl Iterator<Item = &Covered> {
        let unmet = self.coverage.iter().filter(|c| !c.met);
        unmet.chain(self.coverage.iter().filter(|c| c.met))
    }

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskFailure {
    Assignee { reason: String },
    ConnectionFailures(Vec<Failure>),
    NoProgress { turns: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Accept,
    SendBack {
        note: String,
        effort: Option<Effort>,
    },
    Discard {
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangesBy {
    Reviewer,
    Builder,
    Check,
    Conflict,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Requested,
    ChangesRequested(ChangesBy),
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

    pub fn workers_turn(self) -> bool {
        matches!(self, ReviewState::ChangesRequested(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    PersonDone {
        commit: CommitId,
        note: Option<String>,
    },
    Cancelled(Option<Assignment>, Option<Report>),
    Open,
    Pending(Assignment),
    InProgress(Assignment),
    InReview(Assignment, Report, ReviewState),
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

    pub fn review(&self) -> Option<ReviewState> {
        match self {
            TaskState::InReview(_, _, r) => Some(*r),
            _ => None,
        }
    }

    pub fn approved(&self) -> bool {
        self.review() == Some(ReviewState::Approved)
    }

    pub fn worked_by(&self) -> Option<AgentId> {
        match self {
            TaskState::InProgress(a) => Some(a.assignee),
            TaskState::InReview(a, _, r) if r.workers_turn() => Some(a.assignee),
            _ => None,
        }
    }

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
    Cancelled {
        reason: String,
    },
    Delegated(Assignment),
    Started,
    Scheduled,
    Reassigned {
        assignee: AgentId,
    },
    ProgressNoted(Progress),
    EffortChanged(Effort),
    PrioritySet(Priority),
    SizeSet {
        size: Size,
        why: String,
    },
    SpecLinksSet(Vec<SpecPart>),
    SpecIdsSet(Vec<SpecId>),
    Reported(Report),
    Reviewed(Verdict),
    Merged {
        commit: CommitId,
    },
    MergeFailed {
        conflict: String,
        by: ChangesBy,
    },
    Closed,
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

pub fn next(state: &TaskState, event: &TaskEvent) -> Result<TaskState, Rejected> {
    use TaskEvent as E;
    use TaskState as S;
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
        (S::PersonDone { .. } | S::Cancelled(..), E::BuilderReopened) => Some(S::Open),
        (S::Open, E::Cancelled { .. }) => Some(S::Cancelled(None, None)),
        (S::Open, E::Delegated(a)) if a.starts_at_once() => Some(S::InProgress(fresh(a))),
        (S::Open, E::Delegated(a)) => Some(S::Pending(fresh(a))),
        (
            S::Open,
            E::PrioritySet(_) | E::SpecLinksSet(_) | E::SpecIdsSet(_) | E::SizeSet { .. },
        ) => Some(S::Open),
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
        (S::InReview(a, r, ReviewState::Approved), E::Merged { .. }) => {
            Some(S::Done(a.clone(), r.clone()))
        }
        (S::InReview(a, r, ReviewState::Approved), E::MergeFailed { by, .. }) => Some(S::InReview(
            a.clone(),
            r.clone(),
            ReviewState::ChangesRequested(*by),
        )),
        (S::Done(a, _), E::Reopened { .. }) => Some(S::InProgress(a.clone())),
        (S::Cancelled(Some(a), Some(_)), E::Reopened { .. }) => Some(S::InProgress(a.clone())),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Task,
        state: state.name(),
        event: event.name(),
    })
}
