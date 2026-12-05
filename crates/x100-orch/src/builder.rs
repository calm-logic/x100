//! What the builder's requests do to a project's log. There is one chat per project, with the
//! CEO: the builder's messages go to the CEO only.
//!
//! A message opens no task. A new project is not set up, and the chief answers until it knows
//! enough to set the project up, which opens the builder's first task from the conversation
//! ([`crate::tools`]). After that the chief decides, message by message, whether one is answered
//! in the chat, joins work under way, or opens new work, which it raises at the top of the tree
//! and takes up with `start_task`. Only the last makes a task, so a short answer leaves the task
//! list as it was.

use x100_core::agent::{AgentEvent, AgentState};
use x100_core::appearance::Appearance;
use x100_core::comment::{LineRef, Target};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{ProjectEvent, Seq};
use x100_core::evidence::EvidenceDraft;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, EvidenceId, FileId, JobId, MessageId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, JobState};
use x100_core::ledger::Budgets;
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::Identity;
use x100_core::spec::SpecPart;
use x100_core::task::{Assignment, Opening, Task, TaskState};
use x100_core::team::TeamOp;
use x100_core::time::Clock;

use x100_core::access::{Access, Found, Given, Grant, mentions};

use crate::access::Private;
use crate::ctx::{Events, ProjectCtx, git_of};
use crate::ids::new_id;
use crate::settle::deliver;

/// Why a request was refused.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    WrongState(String),
    /// It breaks a rule, such as the leads' budgets passing the project's total.
    #[error("{0}")]
    Rejected(String),
    #[error(transparent)]
    Store(#[from] x100_store::Error),
}

type Decided<T> = (Events, Result<T, Refused>);

fn refused<T>(e: Refused) -> Decided<T> {
    (Vec::new(), Err(e))
}

pub(crate) fn check_attachments(state: &ProjectState, files: &[FileId]) -> Result<(), Refused> {
    match files.iter().find(|f| state.file(**f).is_none()) {
        Some(f) => Err(Refused::NotFound(format!("no file {f}"))),
        None => Ok(()),
    }
}

fn ceo(state: &ProjectState) -> Result<AgentId, Refused> {
    state
        .project()
        .map(|p| p.ceo)
        .ok_or_else(|| Refused::NotFound("the project has no chief".into()))
}

/// How long a title made from the builder's words may be, so it fits a row of the Tasks tab and a
/// line of the log.
const TITLE: usize = 60;

/// A task title in the builder's own words: the first line of `words` with anything on it, cut on
/// a word boundary, with no closing full stop and a capital first letter. `None` when `words` is
/// blank.
pub(crate) fn title(words: &str) -> Option<String> {
    let line = words.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = match line.strip_suffix('.') {
        Some(rest) if !rest.ends_with('.') => rest,
        _ => line,
    };
    let cut = match line.char_indices().nth(TITLE) {
        None => line.to_owned(),
        Some((end, _)) => {
            let head = &line[..end];
            // A word cut in half reads as a typo, so the cut goes back to the last space, unless
            // that would leave too little to recognise.
            let head = match head.rfind(char::is_whitespace) {
                Some(space) if space >= TITLE / 2 => &head[..space],
                _ => head,
            };
            let head = head.trim_end_matches(|c: char| c.is_whitespace() || ",;:-(".contains(c));
            format!("{head}\u{2026}")
        }
    };
    let mut chars = cut.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// A task the builder delegates to the CEO, at the top of the tree. `title` is what the builder
/// sees it as and `ask` what the CEO works from, which may be the CEO's own wording of the
/// request. `serves` is the part of a spec it is for, which reflection, being about the team
/// rather than the product, has none of.
pub(crate) fn builder_task(
    state: &ProjectState,
    clock: &dyn Clock,
    ceo: AgentId,
    title: String,
    ask: &str,
    attachments: Vec<FileId>,
    serves: Option<SpecPart>,
) -> (TaskId, (Actor, ProjectEvent)) {
    let id = new_id(clock, TaskId::new);
    let task = Task {
        id,
        title,
        ask: ask.to_owned(),
        part: None,
        raised_by: Party::Builder,
        attachments,
        parent: None,
        serves,
        also_serves: Vec::new(),
        spec_ids: Vec::new(),
        codebases: Vec::new(),
    };
    let opening = Opening::Delegated(Assignment {
        delegator: Party::Builder,
        assignee: ceo,
        effort: builder_effort(state, ceo),
        models: vec![],
        parent_tier: None,
        handed_from: None,
        fresh: false,
    });
    (
        id,
        (Actor::Builder, ProjectEvent::TaskOpened { task, opening }),
    )
}

/// The effort the builder's work starts at: high, within the chief's range.
pub(crate) fn builder_effort(state: &ProjectState, ceo: AgentId) -> Effort {
    state
        .project()
        .and_then(|p| p.team.effort(ceo))
        .unwrap_or(EffortRange::FULL)
        .clamp(Effort::High)
}

/// The task the CEO has in progress for the builder, if any. A reflection is not one: it runs
/// beside the builder's work and never keeps a round's task from opening.
pub(crate) fn builder_task_open(state: &ProjectState, ceo: AgentId) -> Option<TaskId> {
    state.tasks().find_map(|t| match &t.state {
        TaskState::InProgress(a)
            if a.delegator == Party::Builder
                && a.assignee == ceo
                && state.reflection_of(t.task.id).is_none() =>
        {
            Some(t.task.id)
        }
        _ => None,
    })
}

/// A message the builder sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub message: MessageId,
    /// Where each path it named with `@` leads, in the order named: what every agent of the
    /// project can read and write from now.
    pub granted: Vec<std::path::PathBuf>,
}

/// The builder's message to the chief. Each path it names with `@` is looked at first, and
/// granted read-write in the same append as the message, before the chief's turn on it, with a
/// notice in the chat that says where each leads; one that cannot be granted, or that could be
/// read as a longer path that exists too, refuses the whole message, naming why, so nothing
/// reaches the chief that names a path its sandbox does not show. Blocks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn send_chat(
    ctx: &ProjectCtx,
    daemon: &x100_store::DaemonLog,
    private: &Private,
    body: String,
    attachments: Vec<FileId>,
    in_reply_to: Option<MessageId>,
    pick: Option<x100_core::message::ChatPick>,
) -> Result<Sent, Refused> {
    let private = ctx.store.log.with_state(|s| private.with_project(s));
    let mut named: Vec<(String, Found)> = Vec::new();
    for m in mentions(&body) {
        if let Some(why) = crate::access::ambiguous(&m) {
            return Err(Refused::Rejected(why));
        }
        let found = crate::access::look(&m.path, &private).map_err(|why| {
            Refused::Rejected(format!(
                "{} cannot be given to the agents: {why}",
                m.written
            ))
        })?;
        if !named.iter().any(|(_, n)| n.path == found.path) {
            named.push((m.written, found));
        }
    }
    ctx.commit(|s, clock| -> Decided<Sent> {
        let ceo = match ceo(s) {
            Ok(c) => c,
            Err(e) => return refused(e),
        };
        if let Err(e) = check_attachments(s, &attachments) {
            return refused(e);
        }
        if in_reply_to.is_some_and(|m| s.message(m).is_none()) {
            return refused(Refused::NotFound("no such message to reply to".into()));
        }
        if let Some(wanted) = pick.as_ref().and_then(|p| p.model.as_ref()) {
            let allowed = s.project().is_some_and(|p| {
                daemon.with_state(|d| {
                    d.harnesses().any(|h| {
                        p.settings.allowed.contains(&h.id)
                            && h.models.iter().any(|m| m.model == *wanted)
                    })
                })
            });
            if !allowed {
                return refused(Refused::Rejected(format!(
                    "model `{}` is not allowed in this project",
                    wanted.0
                )));
            }
        }
        let id = new_id(clock, MessageId::new);
        let message = Message {
            id,
            route: Route::BuilderToCeo,
            body: body.clone(),
            attachments: attachments.clone(),
            in_reply_to,
            question: None,
        };
        let mut events = Vec::new();
        // The pick goes first, so the chief's turn on the message runs on it.
        if let Some(pick) = pick.map(|p| p.normalized())
            && s.project().map(|p| &p.chat_pick) != Some(&pick)
        {
            events.push((Actor::Builder, ProjectEvent::ChatPickSet(pick)));
        }
        events.push((Actor::Builder, ProjectEvent::MessageSent(message)));
        let mut said = Vec::new();
        for (written, f) in &named {
            let had = s.granted(&f.path, Access::ReadWrite).is_some();
            said.push(format!(
                "{}, named {written}{}",
                f.path.display(),
                if had { ", which they had already" } else { "" }
            ));
            if !had {
                let grant = Grant {
                    path: f.path.clone(),
                    kind: f.kind,
                    access: Access::ReadWrite,
                    given: Given::Mention {
                        message: id,
                        written: Some(written.clone()),
                    },
                };
                events.push((Actor::Builder, ProjectEvent::AccessGranted(grant)));
            }
        }
        if !said.is_empty() {
            let body = format!(
                "Your message gave every agent of this project, to read and write:\n{}",
                said.join("\n")
            );
            events.push(crate::route::notice(clock, body));
        }
        events.push(deliver(clock, ceo, InboxItem::Message { message: id }));
        let granted = named.into_iter().map(|(_, f)| f.path).collect();
        (
            events,
            Ok(Sent {
                message: id,
                granted,
            }),
        )
    })?
}

/// The builder takes back a path given to the project's agents. Blocks.
pub(crate) fn revoke_access(ctx: &ProjectCtx, path: &std::path::Path) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        if !s.grants().any(|g| g.grant.path == path) {
            return refused(Refused::NotFound(format!(
                "{} is not granted to this project",
                path.display()
            )));
        }
        let event = ProjectEvent::AccessRevoked {
            path: path.to_owned(),
        };
        (vec![(Actor::Builder, event)], Ok(()))
    })?
}

/// The builder renames a project its CEO has set up. Its intent and its code directory stay.
/// Blocks.
pub(crate) fn rename(ctx: &ProjectCtx, name: String) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        let name = name.trim();
        if name.is_empty() {
            return refused(Refused::Rejected("a project's name cannot be empty".into()));
        }
        let Some(identity) = s.project().and_then(|p| p.identity.clone()) else {
            return refused(Refused::WrongState(
                "the project is not set up yet: its chief names it first".into(),
            ));
        };
        let renamed = Identity {
            name: name.to_owned(),
            ..identity
        };
        (
            vec![(Actor::Builder, ProjectEvent::Renamed(renamed))],
            Ok(()),
        )
    })?
}

/// The builder comments on a task (including its evidence), a spec item, or a file, which wakes
/// its owner; or on a line of a task's merge, which wakes the agent that wrote the line. Optional
/// evidence items are created and linked to the comment atomically. Blocks.
pub(crate) fn comment(
    ctx: &ProjectCtx,
    on: Target,
    body: String,
    in_reply_to: Option<CommentId>,
    at: Option<LineRef>,
    evidence: Vec<EvidenceDraft>,
) -> Result<(CommentId, Vec<EvidenceId>), Refused> {
    ctx.commit(|s, clock| -> Decided<(CommentId, Vec<EvidenceId>)> {
        if s.thread(on.clone()).is_none() {
            return refused(Refused::NotFound(format!("there is no {on} to comment on")));
        }
        let line = match (&at, &on) {
            (None, _) => None,
            (Some(at), Target::Task(task)) => {
                let Some(git) = git_of(s) else {
                    return refused(Refused::WrongState(
                        "the project has no code to comment on".into(),
                    ));
                };
                match crate::comments::anchor(s, &git, *task, at) {
                    Ok(line) => Some(line),
                    Err(e) => return refused(Refused::Rejected(e)),
                }
            }
            (Some(_), Target::File(_) | Target::SpecItem { .. } | Target::Spec(_)) => {
                return refused(Refused::Rejected(
                    "a line is commented on in a task's merge, not a file or specification".into(),
                ));
            }
        };
        match crate::comments::post(
            s,
            clock,
            Party::Builder,
            on.clone(),
            &body,
            in_reply_to,
            line,
            &[],
            &evidence,
        ) {
            Ok((id, ev_ids, events)) => (events, Ok((id, ev_ids))),
            Err(e) => refused(Refused::Rejected(e)),
        }
    })?
}

/// The builder sends a task's merge back with a note: held for review, or stopped by a check
/// that could not run. Blocks.
pub(crate) fn send_back(ctx: &ProjectCtx, task: TaskId, note: String) -> Result<(), Refused> {
    ctx.commit(|s, clock| -> Decided<()> {
        if s.task(task).is_none() {
            return refused(Refused::NotFound(format!("no task {task}")));
        }
        match crate::merging::send_back(s, clock, task, &note) {
            Ok(events) => (events, Ok(())),
            Err(e) => refused(Refused::WrongState(e)),
        }
    })?
}

/// The builder sets or changes a task's size and says why. Blocks.
pub(crate) fn set_task_size(
    ctx: &ProjectCtx,
    task: TaskId,
    size: x100_core::size::Size,
    why: String,
) -> Result<(), Refused> {
    ctx.commit(|s, _clock| -> Decided<()> {
        if s.task(task).is_none() {
            return refused(Refused::NotFound(format!("no task {task}")));
        }
        let why = why.trim();
        if why.is_empty() {
            return refused(Refused::Rejected(
                "say why the size changes: it shows in the task's timeline".into(),
            ));
        }
        if let Err(e) = s.size_authority(task, Actor::Builder) {
            return refused(Refused::WrongState(e));
        }
        if s.task(task).and_then(|t| t.size) == Some(size) {
            return refused(Refused::Rejected(format!(
                "task {task} already has size {}: nothing to change",
                size.words()
            )));
        }
        (
            vec![(
                Actor::Builder,
                ProjectEvent::Task {
                    task,
                    event: x100_core::task::TaskEvent::SizeSet {
                        size,
                        why: why.to_owned(),
                    },
                },
            )],
            Ok(()),
        )
    })?
}

/// The builder runs a check that could not run once more: the merge is made ready again on what
/// it goes into as it is now, and checked. Blocks.
pub(crate) fn check_again(ctx: &ProjectCtx, task: TaskId) -> Result<(), Refused> {
    let w = ctx.writer();
    let stage = w.read(|s| match s.task(task) {
        None => Err(Refused::NotFound(format!("no task {task}"))),
        Some(_) => s
            .merge_of(task)
            .map(|v| v.stage())
            .ok_or_else(|| Refused::WrongState(format!("task {task} is not waiting to be merged"))),
    })?;
    if stage != x100_core::fold::MergeStage::CheckStuck {
        return Err(Refused::WrongState(format!(
            "task {task}'s check is not waiting for you: only one that could not run is run again"
        )));
    }
    crate::merging::again(ctx, &w, task).map_err(Refused::Rejected)
}

/// The diff of task `task`'s merge made ready, page `page` of it. Blocks.
pub(crate) fn merge_diff(
    ctx: &ProjectCtx,
    task: TaskId,
    page: usize,
) -> Result<x100_core::review::MergeDiff, Refused> {
    let (commit, git) = ctx.store.log.with_state(|s| {
        let view = s
            .merge_of(task)
            .ok_or_else(|| Refused::NotFound(format!("task {task} is not waiting to be merged")))?;
        let commit = view.candidate.cloned().ok_or_else(|| {
            Refused::WrongState(format!("task {task}'s merge is not made ready yet"))
        })?;
        let git = git_of(s)
            .ok_or_else(|| Refused::WrongState("the project has no code directory".into()))?;
        Ok::<_, Refused>((commit, git))
    })?;
    let base = git
        .first_parent(&commit)
        .ok()
        .flatten()
        .ok_or_else(|| Refused::WrongState("the merge made ready cannot be read".into()))?;
    let found = git
        .diff_page(&base, &commit, page, x100_core::review::PAGE_LINES)
        .map_err(|e| Refused::Rejected(format!("the diff could not be read: {e}")))?;
    if page > 0 && page >= found.pages {
        return Err(Refused::NotFound(format!(
            "the diff has {} pages, from 0",
            found.pages
        )));
    }
    Ok(x100_core::review::MergeDiff {
        task,
        base,
        commit,
        changed: found.changed,
        files: found.files,
        page,
        pages: found.pages,
    })
}

/// The builder cancels a job an agent scheduled. Waits on it end, as it can no longer fire.
/// Blocks.
pub(crate) fn cancel_job(ctx: &ProjectCtx, job: JobId) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        match s.job(job).map(|j| j.state) {
            None => refused(Refused::NotFound(format!("no job {job}"))),
            Some(JobState::Scheduled { .. }) => {
                let event = ProjectEvent::Job {
                    job,
                    event: JobEvent::Cancelled { by: Actor::Builder },
                };
                (vec![(Actor::Builder, event)], Ok(()))
            }
            Some(other) => refused(Refused::WrongState(format!(
                "job {job} is {}, not scheduled",
                other.name()
            ))),
        }
    })?
}

/// The builder reverts a change to the team from its history: the change that undoes it, worked
/// out from the log alone, appended as one event with word of it to the chief. A change the team
/// has moved on from is refused with why. Blocks.
pub(crate) fn revert_team_change(ctx: &ProjectCtx, change: Seq) -> Result<(), Refused> {
    ctx.commit(|s, clock| -> Decided<()> {
        if s.team_change(change).is_none() {
            return refused(Refused::NotFound(format!(
                "there is no change to the team at event {}",
                change.0
            )));
        }
        let undo = match s.revert(change) {
            Ok(undo) => undo,
            Err(why) => return refused(Refused::WrongState(why.0)),
        };
        let Some(ceo) = s.project().map(|p| p.team.ceo()) else {
            return refused(Refused::NotFound("no project".into()));
        };
        let events = vec![
            (Actor::Builder, ProjectEvent::TeamChanged(undo)),
            deliver(clock, ceo, InboxItem::TeamReverted { change }),
        ];
        (events, Ok(()))
    })?
}

/// An agent on the team and not retired.
fn live(state: &ProjectState, agent: AgentId) -> Result<(), Refused> {
    match state.agent(agent).map(|a| &a.state) {
        Some(AgentState::Retired) => Err(Refused::WrongState(format!("{agent} is retired"))),
        Some(_) => Ok(()),
        None => Err(Refused::NotFound(format!("no agent {agent}"))),
    }
}

/// The builder sets a lead's budget, which the leads' budgets together may not take past the
/// project's total. Blocks.
pub(crate) fn set_budget(ctx: &ProjectCtx, lead: AgentId, budget: Money) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        if let Err(e) = live(s, lead) {
            return refused(e);
        }
        let Some(project) = s.project() else {
            return refused(Refused::NotFound("no project".into()));
        };
        let op = TeamOp::SetBudget {
            agent: lead,
            budget,
        };
        let shaped = match project.team.apply(&op) {
            Ok(t) => t,
            Err(e) => return refused(Refused::Rejected(e.to_string())),
        };
        if let Err(e) = Budgets::in_force(&project.settings, &shaped).check_leads() {
            return refused(Refused::Rejected(e.to_string()));
        }
        let event = ProjectEvent::Agent {
            agent: lead,
            event: AgentEvent::BudgetSet(budget),
        };
        (vec![(Actor::Builder, event)], Ok(()))
    })?
}

/// The builder sets an agent's effort range. Blocks.
pub(crate) fn set_effort(
    ctx: &ProjectCtx,
    agent: AgentId,
    range: EffortRange,
) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        if let Err(e) = live(s, agent) {
            return refused(e);
        }
        let event = ProjectEvent::Agent {
            agent,
            event: AgentEvent::EffortSet(range),
        };
        (vec![(Actor::Builder, event)], Ok(()))
    })?
}

/// The builder changes how an agent looks. Blocks.
pub(crate) fn set_appearance(
    ctx: &ProjectCtx,
    agent: AgentId,
    look: Appearance,
) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        if let Err(e) = live(s, agent) {
            return refused(e);
        }
        let event = ProjectEvent::Agent {
            agent,
            event: AgentEvent::AppearanceSet(look),
        };
        (vec![(Actor::Builder, event)], Ok(()))
    })?
}

/// The builder's verdict on a report that waits on its review: the chief's on the builder's own
/// task, which a failed report leaves In review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuilderVerdict {
    /// Approve: x100 lands what the task holds, if anything, and it is Done.
    Approve,
    /// Cancel it, for the reason given.
    Cancel { reason: String },
}

/// The builder approves or cancels a report it reviews. Returns whether a landing follows, for
/// the caller to drive. Blocks.
pub(crate) fn review(
    ctx: &ProjectCtx,
    task: TaskId,
    verdict: BuilderVerdict,
) -> Result<bool, Refused> {
    use x100_core::task::{ReviewState, TaskEvent, Verdict};
    ctx.commit(|s, _clock| -> Decided<bool> {
        let Some(rec) = s.task(task) else {
            return refused(Refused::NotFound(format!("no task {task}")));
        };
        match &rec.state {
            TaskState::InReview(a, _, ReviewState::Requested) if a.reviewer() == Party::Builder => {
            }
            TaskState::InReview(a, ..) if a.reviewer() != Party::Builder => {
                return refused(Refused::WrongState(format!(
                    "task {task} is reviewed by {}, not by you",
                    crate::tools::who(s, a.reviewer())
                )));
            }
            other => {
                return refused(Refused::WrongState(format!(
                    "task {task} is {}{}: only a report waiting on your review is approved or \
                     cancelled",
                    other.name(),
                    other
                        .review()
                        .map_or(String::new(), |r| format!(", {}", r.words()))
                )));
            }
        }
        let (verdict, lands) = match verdict {
            BuilderVerdict::Approve => (Verdict::Accept, true),
            BuilderVerdict::Cancel { reason } => {
                let reason = reason.trim().to_owned();
                if reason.is_empty() {
                    return refused(Refused::Rejected(
                        "say why it is cancelled: the log keeps the reason".into(),
                    ));
                }
                (Verdict::Discard { reason }, false)
            }
        };
        (
            vec![(
                Actor::Builder,
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::Reviewed(verdict),
                },
            )],
            Ok(lands),
        )
    })?
}
