//! The Tasks tab as a living roadmap, as both interfaces draw it: the task tree, opened on what is
//! being worked on now and what is planned next, with finished work folded away behind one
//! control that says how much there is, and any branch collapsed or opened by the builder. Each
//! task, and each file, opens to its thread: the ask, the comments and the evidence in the order
//! they happened.
//!
//! What is shown is worked out from the folded state and the builder's [`Folding`] alone, so the
//! desktop app and the terminal interface show the same rows and say the same words.

use std::collections::{BTreeSet, HashMap};

use x100_core::comment::{Said, Target};
use x100_core::control::StopTarget;
use x100_core::evidence::{EvidenceKind, Step};
use x100_core::fold::{ProjectState, Rollup, Stuck, TaskRecord, Waiting, WaitingKind};
use x100_core::id::{AgentId, EvidenceId, FileId, SpecDocId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{Level, Outcome, Phase, ReviewState, TaskState};
use x100_core::task_search::{Matcher, Numbered, OPEN, TaskFilter, TaskStatus, ancestors};

use crate::words;

/// A task's own status, as its row shows it: the status, with the review state beside In review.
/// Whether anyone is on it now is the row's `live` flag, apart from the status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Cancelled,
    Open,
    /// Assigned, and its assignee has not started it.
    Pending,
    InProgress,
    /// In progress, and a stop of the builder's covers it.
    Stopped,
    /// Its merge request is open, with its review state; `failed` when the report says it could
    /// not be done.
    InReview {
        review: ReviewState,
        failed: bool,
    },
    Done,
    /// Closed with a failed report its delegator accepted: finished, and nothing it asked for done.
    Failed,
}

impl Status {
    pub fn of(p: &ProjectState, t: &TaskRecord) -> Status {
        let failed = |r: &x100_core::task::Report| matches!(r.outcome, Outcome::Failed(_));
        match &t.state {
            TaskState::Open => Status::Open,
            TaskState::Cancelled(..) => Status::Cancelled,
            TaskState::Pending(_) => Status::Pending,
            TaskState::InProgress(_) if p.stop_covering(t.task.id).is_some() => Status::Stopped,
            TaskState::InProgress(_) => Status::InProgress,
            TaskState::InReview(_, r, review) => Status::InReview {
                review: *review,
                failed: failed(r),
            },
            TaskState::Done(_, r) if failed(r) => Status::Failed,
            TaskState::Done(..) => Status::Done,
        }
    }

    pub fn label(self) -> &'static str {
        use x100_core::task::ChangesBy as By;
        match self {
            Status::Open => TaskStatus::Open.label(),
            Status::Cancelled => TaskStatus::Cancelled.label(),
            Status::Pending => TaskStatus::Pending.label(),
            Status::InProgress => TaskStatus::InProgress.label(),
            Status::Stopped => "Stopped",
            Status::InReview { failed: true, .. } => "Failed, in review",
            Status::InReview { review, .. } => match review {
                ReviewState::Requested => "In review \u{b7} review requested",
                ReviewState::Approved => "In review \u{b7} approved",
                ReviewState::ChangesRequested(By::Reviewer) => "In review \u{b7} changes requested",
                ReviewState::ChangesRequested(By::Builder) => {
                    "In review \u{b7} changes requested by the builder"
                }
                ReviewState::ChangesRequested(By::Check) => "In review \u{b7} check failed",
                ReviewState::ChangesRequested(By::Conflict) => "In review \u{b7} conflict",
                ReviewState::ChangesRequested(By::Rebase) => "In review \u{b7} needs rebase",
            },
            Status::Done => "Done",
            Status::Failed => "Failed",
        }
    }
}

/// How the tasks under a task stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Below {
    pub tasks: usize,
    pub finished: usize,
    pub failed: usize,
    pub recordings: usize,
}

impl Below {
    /// "1 of 5 done, 1 failed · 3 recordings". A task that failed is closed but not done.
    pub fn words(&self) -> String {
        let mut out = format!(
            "{} of {} done",
            self.finished.saturating_sub(self.failed),
            self.tasks
        );
        if self.failed > 0 {
            out.push_str(&format!(", {} failed", self.failed));
        }
        match self.recordings {
            0 => {}
            1 => out.push_str(" \u{b7} 1 recording"),
            n => out.push_str(&format!(" \u{b7} {n} recordings")),
        }
        out
    }
}

/// One worker assigned to or actively working on a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerBadge {
    pub id: AgentId,
    pub role: String,
    pub appearance: x100_core::appearance::Appearance,
    pub working: bool,
}

/// One row of the roadmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: TaskId,
    /// Its place in the order the tasks were opened, from 1, which never changes.
    pub number: usize,
    /// How deep it is: 0 at the top of the tree.
    pub depth: usize,
    pub level: Level,
    pub title: String,
    pub status: Status,
    /// How its branch stands, itself included: live, planned, or finished.
    pub branch: Phase,
    /// An agent is at work on it.
    pub live: bool,
    /// The signals about it, oldest first, in words: "sent back", "accepted first time".
    pub signals: Vec<String>,
    pub part: String,
    pub raised_by: String,
    /// Short labels of the spec sections or line items this task links to.
    pub serves: Vec<String>,
    /// Workers assigned to this task (plus active workers on subtasks).
    pub workers: Vec<WorkerBadge>,
    /// The tasks under it, `None` when it has none.
    pub below: Option<Below>,
    /// The builder collapsed it: nothing under it is shown.
    pub collapsed: bool,
    /// What waits for the builder on this task, and on the tasks under it.
    pub needs_you: usize,
    pub needs_you_below: usize,
    /// Comments in its thread.
    pub comments: usize,
    /// Its place in the queue, which a list marks when it is urgent or later.
    pub priority: x100_core::capacity::Priority,
    /// Its estimated size, 1 to 5, which a list shows next to its priority as a badge such as
    /// "S3". `None` for a task nobody sized.
    pub size: Option<x100_core::size::Size>,
    /// The filter does not pass it: it is shown for the tasks under it that it does pass.
    pub context: bool,
}

/// Every task in the order it was opened, which is what numbers it: the first is `T-001`.
pub fn opened_order(p: &ProjectState) -> Vec<&TaskRecord> {
    p.opened_tasks()
}

/// Each task's number, from 1, in [`opened_order`]. A number never changes.
pub fn task_numbers(p: &ProjectState) -> HashMap<TaskId, usize> {
    opened_order(p)
        .iter()
        .enumerate()
        .map(|(i, t)| (t.task.id, i + 1))
        .collect()
}

pub use x100_core::task::task_code;

/// A priority and a size as a list shows them: the priority only when it is not normal, then the
/// size as a badge.
pub fn marks(
    priority: x100_core::capacity::Priority,
    size: Option<x100_core::size::Size>,
) -> String {
    let mut marks = Vec::new();
    if !priority.is_normal() {
        marks.push(words::priority(priority).to_owned());
    }
    if let Some(size) = size {
        marks.push(size.badge());
    }
    marks.join(", ")
}

impl Row {
    /// The task's number as the builder sees it: `T-007`.
    pub fn code(&self) -> String {
        task_code(self.number)
    }

    /// The marks after its status in a list: its priority when it is urgent or later, and its
    /// size as a badge, such as `urgent, S3`. Empty for a normal task nobody sized.
    pub fn marks(&self) -> String {
        marks(self.priority, self.size)
    }

    /// What its line says of what waits for the builder: on it, or hidden under it when it is
    /// collapsed.
    pub fn needs_words(&self) -> Option<String> {
        match (self.needs_you, self.collapsed, self.needs_you_below) {
            (0, true, n) if n > 0 => Some(format!("{n} below need you")),
            (0, _, _) => None,
            _ => Some("Needs you".into()),
        }
    }
}

/// What the builder chose to see: the tasks the filter passes, with the tasks they are under for
/// context, and the branches it collapsed. Held by the interface, per project, for as long as it
/// runs; the log holds none of it. It opens on the work not yet finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folding {
    pub filter: TaskFilter,
    pub collapsed: BTreeSet<TaskId>,
}

impl Default for Folding {
    fn default() -> Self {
        Folding {
            filter: TaskFilter::open(),
            collapsed: BTreeSet::new(),
        }
    }
}

impl Folding {
    /// Every task, finished or not, under no other condition.
    pub fn everything() -> Folding {
        Folding {
            filter: TaskFilter::default(),
            collapsed: BTreeSet::new(),
        }
    }

    /// Collapses an open branch, or opens a collapsed one.
    pub fn toggle(&mut self, task: TaskId) {
        if !self.collapsed.remove(&task) {
            self.collapsed.insert(task);
        }
    }

    /// Finished work is shown: the filter's statuses take Done, or it names none.
    pub fn showing_finished(&self) -> bool {
        self.filter.status.is_empty() || self.filter.status.contains(&TaskStatus::Done)
    }

    /// Shows every status, or only the work not yet finished.
    pub fn toggle_finished(&mut self) {
        self.filter.status = if self.showing_finished() {
            OPEN.to_vec()
        } else {
            Vec::new()
        };
    }
}

/// The roadmap as drawn: the rows in tree order, and how much finished work there is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roadmap {
    pub rows: Vec<Row>,
    /// Tasks whose whole branch is finished, shown or not.
    pub finished: usize,
    /// They are shown, in place in the tree.
    pub showing_finished: bool,
}

impl Roadmap {
    /// The tasks `folding`'s filter passes, each with the tasks it is under, so a finished task
    /// with a follow-up open under it stays in sight as context. A collapsed branch keeps its row
    /// and leaves out what is under it. A filter naming a task or an agent the project lacks
    /// passes nothing.
    pub fn read(p: &ProjectState, folding: &Folding) -> Roadmap {
        let numbers = task_numbers(p);
        let mut keep: HashMap<TaskId, bool> = HashMap::new();
        if let Ok(matcher) = Matcher::new(p, &folding.filter) {
            for (i, task) in opened_order(p).into_iter().enumerate() {
                let numbered = Numbered {
                    number: i + 1,
                    task,
                };
                if matcher.matches(p, numbered) {
                    keep.insert(task.task.id, true);
                    for above in ancestors(p, task) {
                        keep.entry(above).or_insert(false);
                    }
                }
            }
        }
        let mut needs: HashMap<TaskId, usize> = HashMap::new();
        for w in p.waiting() {
            if let Some(t) = waits_on(p, &w) {
                *needs.entry(t).or_default() += 1;
            }
        }
        let mut walk = Walk {
            p,
            folding,
            numbers,
            needs,
            keep,
            out: Roadmap {
                showing_finished: folding.showing_finished(),
                ..Roadmap::default()
            },
        };
        for root in p.roots() {
            walk.visit(root, 0, true);
        }
        walk.out
    }

    /// The words on the control that shows or hides finished work: `None` when there is none.
    pub fn finished_words(&self) -> Option<String> {
        match self.finished {
            0 => None,
            n if self.showing_finished => Some(format!("{n} finished, shown in place")),
            n => Some(format!("{n} finished, folded away")),
        }
    }
}

struct Walk<'a> {
    p: &'a ProjectState,
    folding: &'a Folding,
    numbers: HashMap<TaskId, usize>,
    needs: HashMap<TaskId, usize>,
    /// The tasks shown, each `true` when the filter passes it and `false` when it is shown only
    /// for what is under it.
    keep: HashMap<TaskId, bool>,
    out: Roadmap,
}

impl Walk<'_> {
    /// Adds `t` and what is under it, drawn where `drawn`, and returns what waits for the
    /// builder in its branch.
    fn visit(&mut self, t: &TaskRecord, depth: usize, drawn: bool) -> usize {
        let p = self.p;
        let id = t.task.id;
        // A planned task closed holds no work to show; one cancelled at review shows as Cancelled.
        if matches!(t.state, TaskState::Cancelled(_, None)) {
            return 0;
        }
        let Some(rollup) = p.rollup(id) else {
            return 0;
        };
        if rollup.phase == Phase::Done {
            self.out.finished += 1;
        }
        let kept = self.keep.get(&id).copied();
        let shown = drawn && kept.is_some();
        let collapsed = self.folding.collapsed.contains(&id);
        let at = shown.then(|| {
            let mut row = self.row(t, depth, &rollup, collapsed);
            row.context = kept == Some(false);
            self.out.rows.push(row);
            self.out.rows.len() - 1
        });
        let mut below = 0;
        for child in p.subtasks(id) {
            below += self.visit(child, depth + 1, shown && !collapsed);
        }
        let own = self.needs.get(&id).copied().unwrap_or(0);
        if let Some(at) = at {
            self.out.rows[at].needs_you_below = below;
        }
        own + below
    }

    fn row(&self, t: &TaskRecord, depth: usize, rollup: &Rollup, collapsed: bool) -> Row {
        let p = self.p;
        let id = t.task.id;
        let mut workers = Vec::new();
        let mut seen_workers = BTreeSet::new();
        let mut push_worker = |agent_id: AgentId, working: bool| {
            if seen_workers.insert(agent_id)
                && let Some(a) = p.agent(agent_id)
            {
                workers.push(WorkerBadge {
                    id: agent_id,
                    role: a.role.clone(),
                    appearance: a.appearance,
                    working,
                });
            }
        };
        if let Some(a) = t.state.assignment() {
            push_worker(a.assignee, p.task_is_live(id));
        }
        // Also surface active workers running subtasks under this task.
        let mut stack: Vec<TaskId> = p.subtasks(id).map(|s| s.task.id).collect();
        while let Some(sub_id) = stack.pop() {
            if let Some(sub) = p.task(sub_id) {
                if !sub.state.is_finished()
                    && let Some(a) = sub.state.assignment()
                {
                    push_worker(a.assignee, p.task_is_live(sub_id));
                }
                stack.extend(p.subtasks(sub_id).map(|s| s.task.id));
            }
        }
        Row {
            id,
            number: self.numbers.get(&id).copied().unwrap_or(0),
            depth,
            level: Level::at(depth),
            title: t.task.title.clone(),
            status: Status::of(p, t),
            branch: rollup.phase,
            live: p.task_is_live(id),
            signals: p
                .signals()
                .iter()
                .filter(|s| s.task == Some(id))
                .map(|s| s.kind.words().to_owned())
                .collect(),
            part: t.task.part.clone().unwrap_or_else(|| "-".into()),
            raised_by: party(p, t.task.raised_by),
            serves: t
                .spec_links()
                .iter()
                .map(SpecPart::short_label)
                .chain(t.spec_ids().iter().filter_map(|id| {
                    let spec = p.spec_entity(*id)?;
                    Some(
                        spec.spec
                            .code
                            .clone()
                            .unwrap_or_else(|| spec.spec.title.clone()),
                    )
                }))
                .collect(),
            workers,
            below: (rollup.below > 0).then_some(Below {
                tasks: rollup.below,
                finished: rollup.finished_below,
                failed: rollup.failed_below,
                recordings: rollup.evidence_below,
            }),
            collapsed: collapsed && rollup.below > 0,
            needs_you: self.needs.get(&id).copied().unwrap_or(0),
            needs_you_below: 0,
            comments: t.thread.iter().filter(|e| e.comment().is_some()).count(),
            priority: t.priority,
            size: t.size,
            context: false,
        }
    }
}

/// The task a waiting item is about, where it is about one: a held merge's task, a task the
/// daemon gave up or the builder stopped, or the task the agent it concerns is on. A budget, a
/// pause and a blocked harness are about no one task.
pub fn waits_on(p: &ProjectState, w: &Waiting) -> Option<TaskId> {
    let on = |a: AgentId| p.current_task(a).map(|t| t.task.id);
    match &w.kind {
        WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. } => Some(*task),
        WaitingKind::Stuck {
            why: Stuck::GaveUp { task, .. },
            ..
        } => Some(*task),
        // The project's, not the work the chief is on.
        WaitingKind::Stuck {
            why: Stuck::NotInitialized,
            ..
        } => None,
        WaitingKind::Stopped {
            target: StopTarget::Task(t),
        } => Some(*t),
        WaitingKind::Held { agent, .. }
        | WaitingKind::Stuck { agent, .. }
        | WaitingKind::Stopped {
            target: StopTarget::Agent(agent),
        } => on(*agent),
        WaitingKind::Question { .. } => on(p.project()?.ceo),
        WaitingKind::Budget { .. }
        | WaitingKind::Paused
        | WaitingKind::Harness { .. }
        | WaitingKind::AfterMerge { .. } => None,
    }
}

/// Who said or did something in a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    Builder,
    Agent {
        id: AgentId,
        role: String,
    },
    /// x100 itself: a check it ran.
    Daemon,
}

impl Who {
    pub fn name(&self) -> &str {
        match self {
            Who::Builder => "You",
            Who::Agent { role, .. } => role,
            Who::Daemon => "x100",
        }
    }
}

/// A file attached to an evidence item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFile {
    pub id: FileId,
    pub name: String,
    pub media_type: String,
}

/// A first-class evidence item attached to a comment or posted on a task thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedEvidence {
    pub id: EvidenceId,
    pub environment: String,
    pub kind: String,
    pub detail: Option<String>,
    pub summary: String,
    pub file: Option<AttachedFile>,
}

/// What one entry of a thread is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// The task as it was opened: what it asks.
    Asked { title: String, body: String },
    Comment {
        body: String,
        /// The first line of the comment it answers.
        answers: Option<String>,
        /// The line of the task's merge it is on, in words: "src/site.html, line 12".
        line: Option<String>,
        /// Evidence items created and linked directly to this comment.
        evidence: Vec<AttachedEvidence>,
    },
    /// A recording of the work, with the comments on its file.
    Recording {
        file: FileId,
        name: String,
        media_type: String,
        how: String,
        comments: usize,
    },
    Report {
        failed: bool,
        summary: String,
        recordings: usize,
    },
    /// The task's approved merge, made again on a target that moved since the review: "made
    /// again on main, which had moved 1 commit since the review: it carries the change approved,
    /// so the approval holds".
    Remade { words: String },
    /// The task's size was set or changed: "size set to 3 (Medium): a review round is likely".
    Size { words: String },
    /// A run of the project's check command on the task's merge.
    Check {
        passed: bool,
        /// The command and what came of it: "`cargo test` passed in 14m 2s".
        words: String,
        /// The end of what it printed.
        output: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// When it happened, in words.
    pub at: String,
    pub who: Who,
    pub what: What,
}

/// One link from a task to a spec (whole spec, section, or line item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecLink {
    pub spec: SpecKind,
    pub section: Option<String>,
    pub item: Option<String>,
    pub label: String,
    /// True when the spec is written and no longer holds the named section or line item.
    pub missing: bool,
}

/// A task linked to one or more sections or line items of a spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecTaskLink {
    pub id: TaskId,
    pub code: String,
    pub title: String,
    pub status: Status,
    /// The sections or line items in that spec this task links to.
    pub targets: Vec<String>,
}

/// One numbered, lettered or bulleted point in a spec, with its comment count and linked tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecItemRow {
    pub target: Target,
    pub section: Option<String>,
    pub marker: Option<String>,
    pub code: Option<String>,
    /// The item's text as the Markdown says it: how a document's line is matched to this row.
    pub text: String,
    /// The first-class title the row shows: a curated one as written, a generated one from the
    /// item's words, never its code.
    pub title: String,
    pub comments: usize,
    /// True when the latest comment on this item came from an agent (not the builder), so it
    /// starts unread until the builder opens the item.
    pub latest_comment_from_agent: bool,
    pub linked_tasks: Vec<String>,
    /// True when the item was removed from the latest spec revision but still has comments.
    pub removed: bool,
}

impl SpecItemRow {
    pub fn label(&self) -> String {
        match &self.code {
            Some(code) if code != &self.title => format!("{code} {}", self.title),
            _ => self.title.clone(),
        }
    }
}

/// Every commentable item in `kind`, plus the first-class items the document no longer says, which
/// the record keeps: a curated item, or one with a comment thread or a task linked to it.
pub fn spec_items(p: &ProjectState, kind: SpecKind) -> Vec<SpecItemRow> {
    let Some(rec) = p.spec(kind) else {
        return Vec::new();
    };
    let order = opened_order(p);
    let task_links: Vec<(String, Vec<SpecPart>)> = order
        .into_iter()
        .enumerate()
        .map(|(i, t)| (task_code(i + 1), t.spec_links()))
        .collect();

    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for item in rec.spec.items() {
        let key = item.key();
        let id = p.spec_item_of(kind, &key);
        seen.extend(id);
        let thread = id
            .and_then(|id| p.spec_entity(id))
            .map_or(&[][..], |r| r.thread.as_slice());
        let (comments, latest_comment_from_agent) = {
            let mut count = 0usize;
            let mut latest_agent = false;
            for c in thread.iter().filter_map(|e| e.comment()) {
                count += 1;
                latest_agent = !matches!(c.by, Party::Builder);
            }
            (count, latest_agent)
        };
        let linked_tasks: Vec<String> = task_links
            .iter()
            .filter(|(_, links)| {
                links.iter().any(|link| {
                    link.spec == kind
                        && match link.item.as_deref() {
                            Some(raw) => {
                                raw.eq_ignore_ascii_case(item.text)
                                    || item.code.is_some_and(|c| raw.eq_ignore_ascii_case(c))
                                    || raw.eq_ignore_ascii_case(&key)
                            }
                            None => false,
                        }
                })
            })
            .map(|(code, _)| code.clone())
            .collect();
        rows.push(SpecItemRow {
            target: Target::SpecItem {
                spec: kind,
                item: key,
            },
            section: item.section.map(str::to_owned),
            marker: item.marker.map(str::to_owned),
            code: item.code.map(str::to_owned),
            text: item.text.to_owned(),
            title: id.and_then(|id| p.spec_entity(id)).map_or_else(
                || x100_core::spec::title_of(item.text).to_owned(),
                |r| r.spec.title.clone(),
            ),
            comments,
            latest_comment_from_agent,
            linked_tasks,
            removed: false,
        });
    }
    // An item the document no longer says still has its thread, and is shown as removed. A coded
    // one is named by its code, the way the document named it; one without a code by its id.
    for r in p.spec_entities() {
        if r.spec.doc != SpecDocId::legacy(kind) || seen.contains(&r.spec.id) {
            continue;
        }
        let mut comments = 0usize;
        let mut latest_comment_from_agent = false;
        for c in r.thread.iter().filter_map(|e| e.comment()) {
            comments += 1;
            latest_comment_from_agent = !matches!(c.by, Party::Builder);
        }
        rows.push(SpecItemRow {
            target: match &r.spec.code {
                Some(code) => Target::SpecItem {
                    spec: kind,
                    item: code.clone(),
                },
                None => Target::Spec(r.spec.id),
            },
            section: None,
            marker: None,
            code: r.spec.code.clone(),
            text: r.spec.title.clone(),
            title: r.spec.title.clone(),
            comments,
            latest_comment_from_agent,
            linked_tasks: Vec::new(),
            removed: true,
        });
    }
    rows
}

/// Every task linked to `kind`, in the order tasks were opened.
pub fn tasks_for_spec(p: &ProjectState, kind: SpecKind) -> Vec<SpecTaskLink> {
    let order = opened_order(p);
    order
        .into_iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let targets: Vec<String> = t
                .spec_links()
                .into_iter()
                .filter(|link| link.spec == kind)
                .map(|link| match (link.section, link.item) {
                    (Some(sec), Some(item)) => format!("{sec} > {item}"),
                    (None, Some(item)) => item,
                    (Some(sec), None) => sec,
                    (None, None) => "Whole spec".into(),
                })
                .collect();
            if targets.is_empty() {
                return None;
            }
            Some(SpecTaskLink {
                id: t.task.id,
                code: task_code(i + 1),
                title: t.task.title.clone(),
                status: Status::of(p, t),
                targets,
            })
        })
        .collect()
}

/// A task's or a file's thread, as the panel or page that opens it shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub on: Target,
    pub title: String,
    /// What it is and how it stands: "Story · T-004 · In progress · serves BRD: Waitlist".
    pub about: String,
    /// Every spec section or line item this task links to.
    pub spec_links: Vec<SpecLink>,
    /// Active (not finished) tasks linked to this spec or spec item.
    pub active_tasks: Vec<SpecTaskLink>,
    /// Who a comment left here reaches.
    pub reaches: String,
    /// The task is finished: a comment reopens nothing.
    pub finished: bool,
    /// Oldest first. A task's opens with its ask.
    pub entries: Vec<Entry>,
    /// The task's merge, while it waits for the builder or its check: "Waits for your review to
    /// merge into main", "Its check holds the merge into main, since 14:02". The thread offers
    /// Review beside it.
    pub merge: Option<String>,
}

impl Thread {
    /// `None` when the project holds no such task, file or spec item.
    pub fn read(p: &ProjectState, on: Target) -> Option<Thread> {
        let said = p.thread(on.clone())?;
        let reaches = p
            .comment_route(on.clone())
            .map_or_else(|| "the chief".to_owned(), |a| role(p, a));
        let mut entries = Vec::with_capacity(said.len() + 1);
        let (title, about, spec_links, active_tasks, finished) = match &on {
            Target::Task(id) => {
                let id = *id;
                let t = p.task(id)?;
                entries.push(Entry {
                    at: words::moment(t.opened),
                    who: who(p, t.task.raised_by),
                    what: What::Asked {
                        title: t.task.title.clone(),
                        body: t.task.ask.clone(),
                    },
                });
                let number = task_numbers(p).get(&id).copied().unwrap_or(0);
                let level = p.level(id).unwrap_or(Level::Task);
                let mut about = format!(
                    "{} \u{b7} {} \u{b7} {}",
                    level.label(),
                    task_code(number),
                    Status::of(p, t).label()
                );
                if let (TaskState::Cancelled(..), Some(reason)) = (&t.state, &t.discarded) {
                    about.push_str(&format!(" \u{b7} {reason}"));
                }
                let links = t.spec_links();
                if !links.is_empty() {
                    let joined = links
                        .iter()
                        .map(SpecPart::short_label)
                        .collect::<Vec<_>>()
                        .join(", ");
                    about.push_str(&format!(" \u{b7} serves {joined}"));
                }
                let spec_links = links
                    .iter()
                    .map(|part| {
                        let missing = p.spec(part.spec).is_some_and(|s| !part.found_in(&s.spec));
                        SpecLink {
                            spec: part.spec,
                            section: part.section.clone(),
                            item: part.item.clone(),
                            label: part.to_string(),
                            missing,
                        }
                    })
                    .collect();
                let finished = t.state.is_finished();
                (
                    t.task.title.clone(),
                    about,
                    spec_links,
                    Vec::new(),
                    finished,
                )
            }
            Target::File(id) => {
                let f = p.file(*id)?;
                let about = format!(
                    "{} \u{b7} added by {} \u{b7} {}",
                    words::kind(&f.file.media_type),
                    party(p, f.file.added_by),
                    words::size(f.file.size)
                );
                (f.file.name.clone(), about, Vec::new(), Vec::new(), false)
            }
            Target::SpecItem { spec, item } => {
                let abbr = words::spec_abbreviation(*spec);
                let found = p.spec(*spec).and_then(|s| s.spec.find_item_by_key(item));
                let (title, about) = match &found {
                    Some(found) => {
                        let about = match found.section {
                            Some(sec) => format!("{abbr} \u{b7} {sec}"),
                            None => abbr.to_owned(),
                        };
                        (found.text.to_owned(), about)
                    }
                    None => (
                        item.clone(),
                        format!("{abbr} \u{b7} removed from latest revision"),
                    ),
                };
                let order = opened_order(p);
                let active_tasks = order
                    .into_iter()
                    .enumerate()
                    .filter(|(_, t)| !t.state.is_finished())
                    .filter_map(|(i, t)| {
                        let matches = t.spec_links().into_iter().any(|link| {
                            if link.spec != *spec {
                                return false;
                            }
                            match (&link.item, &link.section) {
                                (Some(raw), _) => {
                                    raw.eq_ignore_ascii_case(item)
                                        || found.as_ref().is_some_and(|f| {
                                            raw.eq_ignore_ascii_case(f.text)
                                                || f.code
                                                    .is_some_and(|c| raw.eq_ignore_ascii_case(c))
                                        })
                                }
                                (None, Some(sec)) => found.as_ref().is_some_and(|f| {
                                    f.section
                                        .is_some_and(|s| s.eq_ignore_ascii_case(sec.trim()))
                                }),
                                (None, None) => true,
                            }
                        });
                        matches.then(|| SpecTaskLink {
                            id: t.task.id,
                            code: task_code(i + 1),
                            title: t.task.title.clone(),
                            status: Status::of(p, t),
                            targets: Vec::new(),
                        })
                    })
                    .collect();
                (title, about, Vec::new(), active_tasks, false)
            }
            Target::Spec(id) => {
                let s = p.spec_entity(*id)?;
                let doc = p
                    .spec_doc(s.spec.doc)
                    .map(|d| d.doc.title.as_str())
                    .unwrap_or("Spec");
                let about = match &s.spec.subcategory {
                    Some(sub) => format!("{doc} \u{b7} {} / {sub}", s.spec.category),
                    None => format!("{doc} \u{b7} {}", s.spec.category),
                };
                let order = opened_order(p);
                let active_tasks = order
                    .into_iter()
                    .enumerate()
                    .filter(|(_, t)| !t.state.is_finished() && t.task.spec_ids.contains(id))
                    .map(|(i, t)| SpecTaskLink {
                        id: t.task.id,
                        code: task_code(i + 1),
                        title: t.task.title.clone(),
                        status: Status::of(p, t),
                        targets: Vec::new(),
                    })
                    .collect();
                (s.spec.title.clone(), about, Vec::new(), active_tasks, false)
            }
        };
        for e in said {
            let (who_, what) = match &e.said {
                Said::Comment(c) => (
                    who(p, c.by),
                    What::Comment {
                        body: c.body.clone(),
                        answers: c.in_reply_to.and_then(|r| {
                            said.iter()
                                .filter_map(|e| e.comment())
                                .find(|k| k.id == r)
                                .map(|k| crate::wording::snippet(&k.body))
                        }),
                        line: c.at.as_ref().map(|l| {
                            let which = if l.removed.is_some() {
                                "removed line"
                            } else {
                                "line"
                            };
                            format!("{}, {which} {}", l.file, l.line)
                        }),
                        evidence: c
                            .evidence
                            .iter()
                            .filter_map(|eid| attached_evidence(p, *eid))
                            .collect(),
                    },
                ),
                Said::Evidence { file, by } => {
                    let Some(f) = p.file(*file) else { continue };
                    (
                        who(p, *by),
                        What::Recording {
                            file: *file,
                            name: f.file.name.clone(),
                            media_type: f.file.media_type.clone(),
                            how: f.file.evidence.as_ref().map(recorded).unwrap_or_default(),
                            comments: f.thread.iter().filter(|e| e.comment().is_some()).count(),
                        },
                    )
                }
                Said::EvidenceItem { evidence, by } => {
                    let Some(attached) = attached_evidence(p, *evidence) else {
                        continue;
                    };
                    (
                        who(p, *by),
                        What::Comment {
                            body: String::new(),
                            answers: None,
                            line: None,
                            evidence: vec![attached],
                        },
                    )
                }
                Said::Report { by, report } => (
                    who(p, Party::Agent(*by)),
                    What::Report {
                        failed: matches!(report.outcome, Outcome::Failed(_)),
                        summary: report.summary.clone(),
                        recordings: match &report.shown {
                            x100_core::evidence::Shown::Recorded(r) => r.len(),
                            _ => 0,
                        },
                    },
                ),
                Said::Remade(r) => (
                    Who::Daemon,
                    What::Remade {
                        words: r.words(&crate::review::target(p, r.task)),
                    },
                ),
                Said::Size(change) => (
                    match change.by {
                        Actor::Builder => Who::Builder,
                        Actor::Agent(id) => who(p, Party::Agent(id)),
                        Actor::Daemon => Who::Daemon,
                    },
                    What::Size {
                        words: change.words(),
                    },
                ),
                Said::Check(run) => (
                    Who::Daemon,
                    What::Check {
                        passed: run.outcome.passed(),
                        words: crate::review::check_words(run),
                        output: run.output.clone(),
                    },
                ),
            };
            entries.push(Entry {
                at: words::moment(e.at),
                who: who_,
                what,
            });
        }
        let merge = match &on {
            Target::Task(id) => crate::review::waits(p, *id),
            Target::File(_) | Target::SpecItem { .. } | Target::Spec(_) => None,
        };
        Some(Thread {
            on,
            title,
            about,
            spec_links,
            active_tasks,
            reaches,
            finished,
            entries,
            merge,
        })
    }

    /// What the comment box says of where a comment goes.
    pub fn reaches_words(&self) -> String {
        if self.finished {
            format!(
                "This work is finished. A comment reaches {}, which answers here; a change it \
                 asks for is raised as new work under it.",
                self.reaches
            )
        } else {
            format!("A comment reaches {}, which answers here.", self.reaches)
        }
    }
}

/// An evidence item's kind as the clients name it, and what it shows, where it says.
pub fn evidence_kind(kind: &EvidenceKind) -> (String, Option<String>) {
    match kind {
        EvidenceKind::BrowserRecording { of, steps } => {
            let detail = if steps.is_empty() {
                Some(format!("Opened {of}"))
            } else {
                let s: Vec<_> = steps.iter().map(Step::describe).collect();
                Some(format!("Opened {of}, then {}", s.join(", ")))
            };
            ("Recording".into(), detail)
        }
        EvidenceKind::Screenshot { of } => ("Screenshot".into(), Some(of.clone())),
        EvidenceKind::CommandLog { command, exit_code } => {
            let detail = match exit_code {
                Some(code) => format!("{command} (exit {code})"),
                None => command.clone(),
            };
            ("Command log".into(), Some(detail))
        }
        EvidenceKind::Metric { name, value, unit } => {
            let detail = match unit {
                Some(u) if !u.is_empty() => format!("{name}: {value} {u}"),
                _ => format!("{name}: {value}"),
            };
            ("Metric".into(), Some(detail))
        }
        EvidenceKind::EnvironmentHttp(e) => {
            ("Environment HTTP".into(), Some(format!("{:?}", e.status)))
        }
        EvidenceKind::Artifact { media_type } => ("Artifact".into(), Some(media_type.clone())),
    }
}

fn attached_evidence(p: &ProjectState, id: EvidenceId) -> Option<AttachedEvidence> {
    let ev = p.evidence(id)?;
    let environment = p
        .environment(ev.item.captured_on)
        .map(|e| e.name.clone())
        .unwrap_or_else(|| "Local".into());
    let (kind, detail) = evidence_kind(&ev.item.kind);
    let file = ev.item.file.and_then(|fid| {
        let f = p.file(fid)?;
        Some(AttachedFile {
            id: fid,
            name: f.file.name.clone(),
            media_type: f.file.media_type.clone(),
        })
    });
    Some(AttachedEvidence {
        id,
        environment,
        kind,
        detail,
        summary: ev.item.summary.clone(),
        file,
    })
}

/// Where a recording was played from and what was done on it, in words.
pub fn recorded(e: &x100_core::evidence::Evidence) -> String {
    let steps: Vec<String> = e.steps.iter().map(Step::describe).collect();
    if steps.is_empty() {
        format!("Opened {}", e.of)
    } else {
        format!("Opened {}, then {}", e.of, steps.join(", "))
    }
}

fn role(p: &ProjectState, a: AgentId) -> String {
    p.agent(a)
        .map_or_else(|| "an agent".into(), |a| a.role.clone())
}

fn party(p: &ProjectState, by: Party) -> String {
    match by {
        Party::Builder => "You".into(),
        Party::Agent(a) => role(p, a),
    }
}

fn who(p: &ProjectState, by: Party) -> Who {
    match by {
        Party::Builder => Who::Builder,
        Party::Agent(id) => Who::Agent {
            id,
            role: role(p, id),
        },
    }
}
