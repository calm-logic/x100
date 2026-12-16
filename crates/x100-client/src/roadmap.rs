use std::collections::{BTreeSet, HashMap, HashSet};

use x100_core::comment::{Said, Target};
use x100_core::control::StopTarget;
use x100_core::evidence::{EvidenceKind, Step};
use x100_core::fold::{ProjectState, Rollup, Stuck, TaskRecord, Waiting, WaitingKind};
use x100_core::id::{AgentId, EvidenceId, FileId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::spec::SpecLink;
use x100_core::task::{Level, Outcome, Phase, ReviewState, TaskState};
use x100_core::task_search::{Matcher, Numbered, OPEN, TaskFilter, TaskStatus, ancestors};
use x100_core::time::Timestamp;

use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Cancelled,
    Open,
    Pending,
    InProgress,
    Stopped,
    InReview { review: ReviewState, failed: bool },
    Done,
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
            TaskState::PersonDone { .. } | TaskState::Done(..) => Status::Done,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Below {
    pub tasks: usize,
    pub finished: usize,
    pub failed: usize,
    pub recordings: usize,
}

impl Below {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerBadge {
    pub id: AgentId,
    pub name: String,
    pub working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: TaskId,
    pub number: usize,
    pub depth: usize,
    pub level: Level,
    pub title: String,
    pub status: Status,
    pub branch: Phase,
    pub live: bool,
    pub signals: Vec<String>,
    pub part: String,
    pub raised_by: String,
    pub specs: Vec<String>,
    pub workers: Vec<WorkerBadge>,
    pub below: Option<Below>,
    pub collapsed: bool,
    pub needs_you: usize,
    pub needs_you_below: usize,
    pub comments: usize,
    pub priority: x100_core::capacity::Priority,
    pub size: Option<x100_core::size::Size>,
    pub context: bool,
}

pub(crate) fn opened_order(p: &ProjectState) -> Vec<&TaskRecord> {
    p.opened_tasks()
}

pub fn task_numbers(p: &ProjectState) -> HashMap<TaskId, usize> {
    opened_order(p)
        .iter()
        .enumerate()
        .map(|(i, t)| (t.task.id, i + 1))
        .collect()
}

pub use x100_core::task::task_code;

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
    pub fn code(&self) -> String {
        task_code(self.number)
    }

    pub fn marks(&self) -> String {
        marks(self.priority, self.size)
    }

    pub fn needs_words(&self) -> Option<String> {
        match (self.needs_you, self.collapsed, self.needs_you_below) {
            (0, true, n) if n > 0 => Some(format!("{n} open below")),
            (0, _, _) => None,
            _ => Some("Open for you".into()),
        }
    }
}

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
    pub fn everything() -> Folding {
        Folding {
            filter: TaskFilter::default(),
            collapsed: BTreeSet::new(),
        }
    }

    pub fn toggle(&mut self, task: TaskId) {
        if !self.collapsed.remove(&task) {
            self.collapsed.insert(task);
        }
    }

    pub fn showing_finished(&self) -> bool {
        self.filter.status.is_empty() || self.filter.status.contains(&TaskStatus::Done)
    }

    pub fn toggle_finished(&mut self) {
        self.filter.status = if self.showing_finished() {
            OPEN.to_vec()
        } else {
            Vec::new()
        };
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roadmap {
    pub rows: Vec<Row>,
    pub finished: usize,
    pub showing_finished: bool,
}

impl Roadmap {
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
            titles: p
                .conversations()
                .into_iter()
                .map(|c| (c.target, c.title))
                .collect(),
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
    titles: HashMap<x100_core::message::ChatTarget, String>,
    needs: HashMap<TaskId, usize>,
    keep: HashMap<TaskId, bool>,
    out: Roadmap,
}

impl Walk<'_> {
    fn visit(&mut self, t: &TaskRecord, depth: usize, drawn: bool) -> usize {
        let p = self.p;
        let id = t.task.id;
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
                    name: a.name.clone(),
                    working,
                });
            }
        };
        if let Some(a) = t.state.assignment() {
            push_worker(a.assignee, p.task_is_live(id));
        }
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
            raised_by: match t.task.raised_by {
                Party::Agent(a) if p.is_lead(a) => self
                    .titles
                    .get(&p.task_target(t.task.id))
                    .cloned()
                    .unwrap_or_else(|| "the project".into()),
                other => party(p, other),
            },
            specs: p
                .shown_specs(t)
                .iter()
                .map(|l| l.as_str().to_owned())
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

pub(crate) fn waits_on(p: &ProjectState, w: &Waiting) -> Option<TaskId> {
    let on = |a: AgentId| p.current_task(a).map(|t| t.task.id);
    match &w.kind {
        WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. } => Some(*task),
        WaitingKind::Stuck {
            why: Stuck::GaveUp { task, .. },
            ..
        } => Some(*task),
        WaitingKind::Stopped {
            target: StopTarget::Task(t),
        } => Some(*t),
        WaitingKind::Held { agent, .. }
        | WaitingKind::Stuck { agent, .. }
        | WaitingKind::Stopped {
            target: StopTarget::Agent(agent),
        } => on(*agent),
        WaitingKind::Question { .. } => on(p.project()?.lead),
        WaitingKind::Budget { .. }
        | WaitingKind::Paused
        | WaitingKind::Harness { .. }
        | WaitingKind::AfterMerge { .. } => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    Builder,
    Agent { id: AgentId, name: String },
    Daemon,
}

impl Who {
    pub fn name(&self) -> &str {
        match self {
            Who::Builder => "You",
            Who::Agent { name, .. } => name,
            Who::Daemon => "x100",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFile {
    pub id: FileId,
    pub name: String,
    pub media_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedEvidence {
    pub id: EvidenceId,
    pub environment: String,
    pub kind: String,
    pub detail: Option<String>,
    pub summary: String,
    pub file: Option<AttachedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Asked {
        title: String,
        body: String,
    },
    Comment {
        attachments: Vec<AttachedFile>,
        queued_for: Vec<String>,
        body: String,
        answers: Option<String>,
        line: Option<String>,
        evidence: Vec<AttachedEvidence>,
    },
    Recording {
        file: FileId,
        name: String,
        media_type: String,
        how: String,
        comments: usize,
        evidence: Option<AttachedEvidence>,
    },
    Report {
        failed: bool,
        summary: String,
        recordings: usize,
    },
    Remade {
        words: String,
    },
    Size {
        words: String,
    },
    Check {
        passed: bool,
        words: String,
        output: String,
    },
}

impl What {
    pub fn text(&self) -> &str {
        match self {
            What::Asked { body, .. } | What::Comment { body, .. } => body,
            What::Report { summary, .. } => summary,
            What::Recording { name, .. } => name,
            What::Remade { words } | What::Size { words } | What::Check { words, .. } => words,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub transitions: Vec<String>,
    pub at: Timestamp,
    pub who: Who,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub on: Target,
    pub title: String,
    pub about: String,
    pub specs: Vec<SpecLink>,
    pub reaches: String,
    pub finished: bool,
    pub entries: Vec<Entry>,
    pub merge: Option<String>,
}

impl Thread {
    pub fn read(p: &ProjectState, on: Target) -> Option<Thread> {
        let said = p.thread(on.clone())?;
        let mut queued = HashMap::<_, Vec<String>>::new();
        for agent in p.agents() {
            for id in agent.inbox.awaiting_delivery() {
                if let Some(x100_core::inbox::InboxItem::Comment {
                    on: target,
                    comment,
                }) = agent.items.get(&id)
                    && *target == on
                {
                    queued.entry(*comment).or_default().push(agent.name.clone());
                }
            }
        }
        let reaches = p
            .comment_route(on.clone())
            .map_or_else(|| "the project lead".to_owned(), |a| p.name_of(a));
        let mut entries = Vec::with_capacity(said.len() + 1);
        let (title, about, specs, finished) = match &on {
            Target::Task(id) => {
                let id = *id;
                let t = p.task(id)?;
                entries.push(Entry {
                    transitions: Vec::new(),
                    at: t.opened,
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
                let finished = t.state.is_finished();
                let links = p.shown_specs(t).to_vec();
                (t.task.title.clone(), about, links, finished)
            }
            Target::File(id) => {
                let f = p.file(*id)?;
                let about = format!(
                    "{} \u{b7} added by {} \u{b7} {}",
                    words::kind(&f.file.media_type),
                    party(p, f.file.added_by),
                    words::size(f.file.size)
                );
                (f.file.name.clone(), about, Vec::new(), false)
            }
        };
        let recorded_files: HashSet<FileId> = said
            .iter()
            .filter_map(|e| match e.said {
                Said::Evidence { file, .. } => Some(file),
                _ => None,
            })
            .collect();
        let linked: HashSet<_> = said
            .iter()
            .filter_map(|e| e.comment())
            .flat_map(|c| c.evidence.iter())
            .filter_map(|id| p.evidence(*id)?.item.file)
            .collect();
        let mut evidence_by_file: HashMap<FileId, AttachedEvidence> = HashMap::new();
        for e in said {
            if let Said::EvidenceItem { evidence, .. } = &e.said
                && let Some(attached) = attached_evidence(p, *evidence)
                && let Some(fid) = attached.file.as_ref().map(|f| f.id)
                && recorded_files.contains(&fid)
            {
                evidence_by_file.entry(fid).or_insert(attached);
            }
        }
        let mut transitions = match &on {
            Target::Task(id) => p.task(*id)?.transitions.iter(),
            Target::File(_) => [].iter(),
        }
        .peekable();
        let mut changes = |entries: &mut Vec<Entry>, before: Option<x100_core::event::Seq>| {
            while let Some((_, from, to)) =
                transitions.next_if(|(seq, _, _)| before.is_none_or(|at| *seq < at))
            {
                if let Some(last) = entries.last_mut() {
                    last.transitions
                        .push(format!("Status: {} → {}", from.label(), to.label()));
                }
            }
        };
        for e in said {
            changes(&mut entries, Some(e.seq));
            let (who_, what) = match &e.said {
                Said::Comment(c) => (
                    who(p, c.by),
                    What::Comment {
                        attachments: c.attachments.iter().filter(|fid|!c.evidence.iter().any(|id|p.evidence(*id).is_some_and(|ev|ev.item.file==Some(**fid)))).filter_map(|fid|{
                            let f=&p.file(*fid)?.file;
                            Some(AttachedFile{id:*fid,name:f.name.clone(),media_type:f.media_type.clone()})
                        }).collect(),
                        queued_for: queued.remove(&c.id).unwrap_or_default(),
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
                Said::Evidence { file, .. } if linked.contains(file)=>continue,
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
                            evidence: evidence_by_file.remove(file),
                        },
                    )
                }
                Said::EvidenceItem { evidence, by } => {
                    let Some(attached) = attached_evidence(p, *evidence) else {
                        continue;
                    };
                    if attached
                        .file
                        .as_ref()
                        .is_some_and(|f| recorded_files.contains(&f.id))
                    {
                        continue;
                    }
                    (
                        who(p, *by),
                        What::Comment {
                            attachments:Vec::new(),
                        queued_for: Vec::new(),
                            body: String::new(),
                            answers: None,
                            line: None,
                            evidence: vec![attached],
                        },
                    )
                }
                Said::Report { by, report } if entries.last().is_some_and(|e|matches!(e.who,Who::Agent{id,..} if id==*by) && matches!(&e.what,What::Comment{body,..} if body.trim()==report.summary.trim()) && e.transitions.is_empty()) => continue,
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
                        words: r.words(crate::review::TARGET),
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
                transitions: Vec::new(),
                at: e.at,
                who: who_,
                what,
            });
        }
        changes(&mut entries, None);
        let merge = match &on {
            Target::Task(id) => crate::review::waits(p, *id),
            Target::File(_) => None,
        };
        Some(Thread {
            on,
            title,
            about,
            specs,
            reaches,
            finished,
            entries,
            merge,
        })
    }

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

pub fn recorded(e: &x100_core::evidence::Evidence) -> String {
    let steps: Vec<String> = e.steps.iter().map(Step::describe).collect();
    if steps.is_empty() {
        format!("Opened {}", e.of)
    } else {
        format!("Opened {}, then {}", e.of, steps.join(", "))
    }
}

fn party(p: &ProjectState, by: Party) -> String {
    match by {
        Party::Builder => "You".into(),
        Party::Agent(a) => p.name_of(a),
    }
}

fn who(p: &ProjectState, by: Party) -> Who {
    match by {
        Party::Builder => Who::Builder,
        Party::Agent(id) => Who::Agent {
            id,
            name: p.name_of(id),
        },
    }
}
