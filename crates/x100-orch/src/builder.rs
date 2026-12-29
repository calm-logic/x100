use x100_core::comment::{LineRef, Target};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::evidence::EvidenceDraft;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, EvidenceId, FileId, JobId, MessageId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, JobState};
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::project::Identity;
use x100_core::task::{Assignment, Opening, Task, TaskState};
use x100_core::time::Clock;

use x100_core::access::{Access, Found, Given, Grant, mentions};

use crate::access::Private;
use crate::ctx::{Events, ProjectCtx, git_of};
use crate::ids::new_id;
use crate::settle::deliver;

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    WrongState(String),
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

fn check_reply(state: &ProjectState, to: Option<MessageId>) -> Result<(), Refused> {
    let Some(to) = to else {
        return Ok(());
    };
    let Some(original) = state.message(to) else {
        return Err(Refused::NotFound("no such message to reply to".into()));
    };
    if original.is_answered_question() {
        return Err(Refused::WrongState(
            "this question has already been answered, so your answer was not sent".into(),
        ));
    }
    Ok(())
}

fn lead(state: &ProjectState) -> Result<AgentId, Refused> {
    state
        .project()
        .map(|p| p.lead)
        .ok_or_else(|| Refused::NotFound("the project has no project lead".into()))
}

pub(crate) fn builder_task(
    state: &ProjectState,
    clock: &dyn Clock,
    lead: AgentId,
    title: String,
    ask: &str,
    attachments: Vec<FileId>,
) -> (TaskId, (Actor, ProjectEvent)) {
    let id = new_id(clock, TaskId::new);
    let task = Task {
        id,
        title,
        ask: ask.to_owned(),
        part: None,
        conversation: None,
        raised_by: Party::Builder,
        attachments,
        parent: None,
        specs: Vec::new(),
        codebases: Vec::new(),
    };
    let opening = the_leads(state, lead);
    (
        id,
        (Actor::Builder, ProjectEvent::TaskOpened { task, opening }),
    )
}

pub(crate) fn the_leads(state: &ProjectState, lead: AgentId) -> Opening {
    Opening::Delegated(Assignment::new(Party::Builder, lead, builder_effort(state)))
}

pub(crate) fn builder_effort(state: &ProjectState) -> Effort {
    state
        .project()
        .map_or(EffortRange::FULL, |p| p.settings.effort)
        .clamp(Effort::High)
}

pub(crate) fn builder_task_open(state: &ProjectState, lead: AgentId) -> Option<TaskId> {
    state.tasks().find_map(|t| match &t.state {
        TaskState::Pending(a)
        | TaskState::InProgress(a)
        | TaskState::InReview(a, _, x100_core::task::ReviewState::ChangesRequested(_))
            if a.delegator == Party::Builder
                && a.assignee == lead
                && state.reflection_of(t.task.id).is_none() =>
        {
            Some(t.task.id)
        }
        _ => None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub message: MessageId,
    pub granted: Vec<std::path::PathBuf>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn send_chat(
    ctx: &ProjectCtx,
    daemon: &x100_store::DaemonLog,
    private: &Private,
    body: String,
    attachments: Vec<FileId>,
    in_reply_to: Option<MessageId>,
    pick: Option<x100_core::message::ChatPick>,
    target: Option<x100_core::message::ChatTarget>,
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
        let lead = match lead(s) {
            Ok(c) => c,
            Err(e) => return refused(e),
        };
        if body.trim().is_empty() && attachments.is_empty() {
            return refused(Refused::Rejected("the message is empty".into()));
        }
        if let Err(e) = check_attachments(s, &attachments) {
            return refused(e);
        }
        if let Err(e) = check_reply(s, in_reply_to) {
            return refused(e);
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
        use x100_core::message::ChatTarget;
        let reply = in_reply_to.map(|to| s.message_target(to));
        if target.is_some() && reply.is_some() && target != reply {
            return refused(Refused::Rejected(
                "the reply belongs to another conversation".into(),
            ));
        }
        let destination = target.or(reply).unwrap_or_default();
        if s.removed_conversation(destination) {
            return refused(Refused::NotFound("this conversation was removed".into()));
        }
        let thread = match destination {
            ChatTarget::Primary => None,
            ChatTarget::New if s.conversation_root(ChatTarget::Primary).is_none() => {
                return refused(Refused::Rejected(
                    "Send the first message before starting another conversation.".into(),
                ));
            }
            ChatTarget::New => Some(id),
            ChatTarget::Thread(root) if s.message_target(root) == ChatTarget::Thread(root) => {
                Some(root)
            }
            ChatTarget::Thread(_) => {
                return refused(Refused::NotFound(
                    "no such conversation in this project".into(),
                ));
            }
        };
        let message = Message {
            id,
            route: Route::BuilderToLead,
            body: body.clone(),
            attachments: attachments.clone(),
            in_reply_to,
            question: None,
            thread,
            written: None,
            outside: None,
        };
        let mut events = Vec::new();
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
            events.push(crate::route::notice_in(clock, body, thread));
        }
        events.push(deliver(clock, lead, InboxItem::Message { message: id }));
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

pub(crate) fn edit_conversation(
    ctx: &ProjectCtx,
    target: x100_core::message::ChatTarget,
    edit: x100_core::message::ConversationEdit,
) -> Result<x100_core::message::ChatTarget, Refused> {
    use x100_core::message::{ChatTarget, ConversationEdit};
    ctx.commit(|s, clock| {
        let Some(mut root) = s
            .conversation_root(target)
            .filter(|_| !s.removed_conversation(target))
        else {
            return refused(Refused::NotFound("No such conversation".into()));
        };
        let mut edit = edit.clone();
        let mut events = Vec::new();
        let mut result = target;
        match &mut edit {
            ConversationEdit::Rename(title) => {
                *title = title.trim().to_owned();
                if title.is_empty()
                    || title.chars().count() > 120
                    || title.contains(char::is_control)
                    || title.contains(['\u{2028}', '\u{2029}'])
                {
                    return refused(Refused::Rejected(
                        "Use a single line of 1 to 120 characters.".into(),
                    ));
                }
            }
            ConversationEdit::Remove => {
                if s.messages().any(|m| {
                    m.message.is_builder_question()
                        && m.reply.is_none()
                        && s.message_target(m.message.id) == target
                }) {
                    return refused(Refused::WrongState(
                        "Answer the open question before removing this thread.".into(),
                    ));
                }
            }
            ConversationEdit::Fork(point) => {
                let known = if point.key.starts_with("message:") || point.key.starts_with("report:")
                {
                    point.narration.is_none()
                        && s.chat().iter().any(|entry| {
                            if entry.seq != point.through {
                                return false;
                            }
                            let (key, origin) = match entry.item {
                                x100_core::fold::ChatItem::Message(id) => {
                                    (format!("message:{id}"), s.message_target(id))
                                }
                                x100_core::fold::ChatItem::Report { task, .. } => {
                                    (format!("report:{}", entry.seq.0), s.task_target(task))
                                }
                            };
                            key == point.key && s.conversation_contains(target, origin, entry.seq)
                        })
                } else {
                    point
                        .narration
                        .as_ref()
                        .is_some_and(|text| !text.trim().is_empty())
                };
                if !known
                    || point.source != target
                    || point.key.is_empty()
                    || point.key.len() > 1024
                    || Some(point.through) > s.seq()
                    || point
                        .narration
                        .as_ref()
                        .is_some_and(|t| t.len() > 128 * 1024)
                {
                    return refused(Refused::Rejected(
                        "Choose an existing message to fork from.".into(),
                    ));
                }
                let title = s
                    .conversations()
                    .into_iter()
                    .find(|c| c.target == target)
                    .expect("visible conversation")
                    .title;
                root = new_id(clock, MessageId::new);
                result = ChatTarget::Thread(root);
                let mut opening =
                    Message::new(root, Route::DaemonToBuilder, format!("Fork of {title}"));
                opening.thread = Some(root);
                events.push((Actor::Builder, ProjectEvent::MessageSent(opening)));
            }
        }
        events.push((
            Actor::Builder,
            ProjectEvent::ConversationEdited { root, edit },
        ));
        (events, Ok(result))
    })?
}

pub(crate) fn rename(ctx: &ProjectCtx, name: String) -> Result<(), Refused> {
    ctx.commit(|s, _| -> Decided<()> {
        let name = name.trim();
        if name.is_empty() {
            return refused(Refused::Rejected("a project's name cannot be empty".into()));
        }
        let Some(identity) = s.project().map(|p| p.identity.clone()) else {
            return refused(Refused::WrongState("the project does not exist".into()));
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
            (Some(_), Target::File(_)) => {
                return refused(Refused::Rejected(
                    "a line is commented on in a task's merge, not a file".into(),
                ));
            }
        };
        match crate::comments::comment(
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

pub(crate) fn check_again(
    ctx: &ProjectCtx,
    task: TaskId,
) -> Result<x100_core::review::MergeKey, Refused> {
    let w = ctx.writer();
    let stage = w.read(|s| match s.task(task) {
        None => Err(Refused::NotFound(format!("no task {task}"))),
        Some(_) => s
            .task_merge(task)
            .map(|v| v.stage())
            .ok_or_else(|| Refused::WrongState(format!("task {task} is not waiting to be merged"))),
    })?;
    if stage != x100_core::fold::MergeStage::CheckStuck {
        return Err(Refused::WrongState(format!(
            "task {task}'s check is not waiting for you: only one that could not run is run again"
        )));
    }
    let key = w
        .read(|s| s.merge_key(task))
        .ok_or_else(|| Refused::WrongState(format!("task {task} is not waiting to be merged")))?;
    crate::merging::again(ctx, &w, key).map_err(Refused::Rejected)?;
    Ok(key)
}

pub(crate) fn merge_diff(
    ctx: &ProjectCtx,
    task: TaskId,
    page: usize,
    credentials: x100_store::git::CredentialFiles,
) -> Result<x100_core::review::MergeDiff, Refused> {
    let (commit, git) = ctx.store.log.with_state(|s| {
        let view = s
            .task_merge(task)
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
        .diff_page(
            &base,
            &commit,
            page,
            x100_core::review::PAGE_LINES,
            credentials,
        )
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuilderVerdict {
    Approve,
    Cancel { reason: String },
}

fn reviewer_retired(s: &ProjectState, agent: AgentId) -> Option<(Actor, ProjectEvent)> {
    let idle = s.agent(agent).is_some_and(|a| {
        matches!(
            a.state,
            x100_core::agent::AgentState::Idle | x100_core::agent::AgentState::Planned
        )
    });
    idle.then_some((
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: x100_core::agent::AgentEvent::Retired,
        },
    ))
}

pub(crate) fn look_again(ctx: &ProjectCtx, task: TaskId, note: String) -> Result<(), Refused> {
    ctx.commit(|s, clock| -> Decided<()> {
        if s.task(task).is_none() {
            return refused(Refused::NotFound(format!("no task {task}")));
        }
        let Some((run, _)) = s.cannot_see_on(task) else {
            return refused(Refused::WrongState(format!(
                "no Review run of task {task} waits on you: it has not said it cannot see the \
                 work, or it was answered already"
            )));
        };
        let what = InboxItem::LookAgain {
            task,
            note: note.trim().to_owned(),
        };
        let (_, event) = deliver(clock, run.run.agent, what);
        (vec![(Actor::Builder, event)], Ok(()))
    })?
}

pub(crate) fn review(
    ctx: &ProjectCtx,
    task: TaskId,
    verdict: BuilderVerdict,
) -> Result<Option<x100_core::review::MergeKey>, Refused> {
    use x100_core::task::{ReviewState, TaskEvent, Verdict};
    let reviewer = ctx
        .writer()
        .read(|s| s.open_review_of(task).map(|r| r.run.agent));
    let lands = ctx.commit(|s, clock| -> Decided<Option<x100_core::review::MergeKey>> {
        let Some(rec) = s.task(task) else {
            return refused(Refused::NotFound(format!("no task {task}")));
        };
        let unseen = s.cannot_see_on(task).map(|(r, _)| r.run.clone());
        match &rec.state {
            TaskState::InReview(a, _, ReviewState::Requested)
                if a.reviewer() == Party::Builder || unseen.is_some() => {}
            TaskState::InReview(a, ..) if a.reviewer() != Party::Builder => {
                return refused(Refused::WrongState(format!(
                    "task {task} is reviewed by {}, not by you",
                    crate::tools::reviewer(s, task).unwrap_or_default()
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
        let reviewed = (
            Actor::Builder,
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reviewed(verdict.clone()),
            },
        );
        let mut events = vec![reviewed];
        if let (Verdict::Discard { .. }, Some(a)) = (&verdict, rec.state.assignment()) {
            events.extend(crate::tools::curate::nothing_lands(s, clock, task, a));
            let heard = match a.delegator {
                Party::Agent(d) => unseen.as_ref().map(|r| (r.id, d)),
                Party::Builder => s.open_review_of(task).map(|r| (r.run.id, a.assignee)),
            };
            if let Some((run, d)) = heard {
                let what = InboxItem::Reviewed {
                    task,
                    run,
                    verdict: verdict.clone(),
                    by: Party::Builder,
                };
                events.push(deliver(clock, d, what));
            }
        }
        events.extend(unseen.and_then(|run| reviewer_retired(s, run.agent)));
        (events, Ok(s.merge_key(task).filter(|_| lands)))
    })??;
    if let Some(agent) = reviewer {
        ctx.interrupt(agent, Some(task));
    }
    Ok(lands)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use x100_core::testing::{Fernleaf, fernleaf};

    use super::*;

    struct Desk {
        f: Fernleaf,
        ctx: Arc<ProjectCtx>,
        daemon: x100_store::DaemonLog,
        _dir: tempfile::TempDir,
    }

    impl Desk {
        fn new() -> Desk {
            let mut f = fernleaf();
            let dir = tempfile::tempdir().unwrap();
            let ctx = ProjectCtx::holding(dir.path(), std::mem::take(&mut f.log));
            let daemon = x100_store::open_daemon_log(dir.path(), Arc::clone(&ctx.clock)).unwrap();
            Desk {
                f,
                ctx,
                daemon,
                _dir: dir,
            }
        }

        fn answer(&self, body: &str) -> Result<Sent, Refused> {
            let private = Private(Vec::new());
            let question = Some(self.f.budget_question);
            let body = body.to_owned();
            send_chat(
                &self.ctx,
                &self.daemon,
                &private,
                body,
                vec![],
                question,
                None,
                None,
            )
        }

        fn reply(&self, id: u128, route: Route, body: &str) -> (Actor, ProjectEvent) {
            let by = match route {
                Route::BuilderToLead => Actor::Builder,
                _ => Actor::Agent(self.f.lead),
            };
            let reply = Message {
                id: MessageId::from_u128(id),
                route,
                body: body.into(),
                attachments: vec![],
                in_reply_to: Some(self.f.budget_question),
                question: None,
                thread: None,
                written: None,
                outside: None,
            };
            (by, ProjectEvent::MessageSent(reply))
        }

        fn answers(&self) -> Vec<String> {
            self.ctx.store.log.with_state(|s| {
                assert!(
                    s.open_questions()
                        .all(|m| m.message.id != self.f.budget_question)
                );
                s.messages()
                    .filter(|m| {
                        m.message.in_reply_to == Some(self.f.budget_question)
                            && m.message.route == Route::BuilderToLead
                    })
                    .map(|m| m.message.body.clone())
                    .collect()
            })
        }
    }

    #[test]
    fn answers_waiting_for_the_writer_are_refused_once_another_answer_is_written() {
        let desk = Desk::new();
        std::thread::scope(|threads| {
            let writer = desk.ctx.writer();
            let (arrived, arrivals) = std::sync::mpsc::channel();
            desk.ctx.at_the_writer.set(arrived).unwrap();
            let late =
                ["Later", "free-form: Tomorrow"].map(|body| threads.spawn(|| desk.answer(body)));
            for _ in &late {
                arrivals.recv().unwrap();
            }
            writer
                .append(vec![desk.reply(9001, Route::BuilderToLead, "First")])
                .unwrap();
            drop(writer);
            for sent in late {
                let refused = sent.join().unwrap();
                assert!(
                    matches!(refused, Err(Refused::WrongState(_))),
                    "{refused:?}"
                );
            }
        });
        assert_eq!(desk.answers(), ["First"]);
    }

    #[test]
    fn the_builder_still_answers_a_question_the_lead_added_to() {
        let desk = Desk::new();
        desk.ctx
            .writer()
            .append(vec![desk.reply(
                9001,
                Route::LeadToBuilder,
                "The quote runs out on Friday.",
            )])
            .unwrap();
        desk.answer("Spend what it needs.").unwrap();
        assert_eq!(desk.answers(), ["Spend what it needs."]);
        let again = desk.answer("And more.");
        assert!(matches!(again, Err(Refused::WrongState(_))), "{again:?}");
    }
}
