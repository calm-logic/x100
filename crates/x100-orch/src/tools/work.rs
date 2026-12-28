use x100_core::agent::Agent;
use x100_core::capacity::Priority;
use x100_core::comment::Target as CommentTarget;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceDraft, EvidenceKind, Shown};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::harness::ModelChoice;
use x100_core::id::{ActionId, AgentId, FileId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::run::{Run, RunPurpose};
use x100_core::size::Size;
use x100_core::spec::SpecLink;
use x100_core::task::{
    Assignment, ChangesBy, Covered, Opening, Outcome, Progress, Report, ReviewState, Task,
    TaskEvent, TaskFailure, TaskState, Verdict,
};
use x100_core::time::Clock;
use x100_core::tool::{AgentOutcome, Delegated, ToolCall};

use super::{At, MergePlan, Plan, Refusal};
use crate::ctx::Events;
use crate::gate;
use crate::ids::new_id;
use crate::settle::deliver;

pub(super) fn task_event(by: Actor, task: TaskId, event: TaskEvent) -> (Actor, ProjectEvent) {
    (by, ProjectEvent::Task { task, event })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn delegate(
    at: &At,
    name: Option<&str>,
    reuse: Option<RunId>,
    task: &Delegated,
    effort: Effort,
    priority: Priority,
    size: Option<Size>,
    image_generation: bool,
    models: &[ModelChoice],
) -> Result<Plan, Refusal> {
    let me = at.id();
    let held = held_instead(at, task);
    let task = held.as_ref().unwrap_or(task);
    let mut events = Vec::new();
    if name.is_some_and(x100_core::agent::takes_leads_name) {
        return Err(format!(
            "`{}` is the project lead's name: name the new agent for the work it does",
            x100_core::agent::LEAD_NAME
        ));
    }
    admitted(at)?;
    let range = at.project.settings.effort;
    let assignee = match reuse {
        Some(run) => reused(at, run, name)?,
        None => new_id(at.ctx.clock, AgentId::new),
    };
    let mut assignment = Assignment::new(Party::Agent(me), assignee, range.clamp(effort));
    let image_generation = image_generation
        || matches!(task, Delegated::Held(id)
        if at.state.task(*id).and_then(|t| t.state.assignment()).is_some_and(|a| a.image_generation));
    if image_generation {
        let (Some(daemon), Some(installed)) = (at.ctx.daemon, at.ctx.installed) else {
            return Err("cannot verify an allowed Codex login for image generation".into());
        };
        crate::images::check(at.project, daemon, installed, assignment.effort)?;
    }
    assignment.image_generation = image_generation;
    assignment.models = super::team::validate_models(at, models, range)?;
    assignment.parent_tier = at.lease_tier();
    assignment.parent_run = at.lease_run();
    assignment.reuse = reuse;
    let given = TaskEvent::Delegated;
    let id = match task {
        Delegated::New {
            title,
            ask,
            attachments,
            parent,
            specs,
            codebases,
        } => {
            if title.trim().is_empty() {
                return Err("a task needs a title".into());
            }
            at.files_exist(attachments)?;
            if !specs.is_empty() {
                at.specs(specs)?;
            }
            for cid in codebases {
                if at.state.codebase(*cid).is_none() {
                    return Err(format!("there is no codebase {cid}"));
                }
            }
            let parent = delegated_parent(at, *parent)?;
            first_version_first(at, parent)?;
            let id = new_id(at.ctx.clock, TaskId::new);
            let task = Task {
                id,
                title: title.clone(),
                ask: ask.clone(),
                part: None,
                conversation: at.conversation(),
                raised_by: Party::Agent(me),
                attachments: attachments.clone(),
                parent: Some(parent),
                specs: specs.clone(),
                codebases: codebases.clone(),
            };
            events.push((
                Actor::Agent(me),
                ProjectEvent::TaskOpened {
                    task,
                    opening: Opening::Delegated(assignment.clone()),
                },
            ));
            id
        }
        Delegated::Raised(id) => {
            let raised = at
                .state
                .task(*id)
                .ok_or_else(|| format!("there is no task {id}"))?;
            if raised.assigned_to_builder {
                return Err("this task is assigned to the builder".into());
            }
            if !matches!(raised.state, TaskState::Open) {
                return Err(format!(
                    "task {id} is {}: only a raised task that nobody holds can be delegated",
                    raised.state.name()
                ));
            }
            match raised.task.parent {
                _ if at.is_lead() && at.state.builders_work(raised.task.parent) => {}
                Some(p) if at.state.holds_branch(me, p) => {}
                _ => {
                    return Err(format!(
                        "task {id} is not part of a task you hold: you delegate only parts of \
                         your own work. Its owner, who holds the task above it, hands it out"
                    ));
                }
            }
            events.push(task_event(Actor::Agent(me), *id, given(assignment.clone())));
            *id
        }
        Delegated::Held(id) => {
            handed_on(at, *id)?;
            events.push(task_event(Actor::Agent(me), *id, given(assignment.clone())));
            *id
        }
    };
    let title = at.state.task(id).map_or_else(
        || match task {
            Delegated::New { title, .. } => title.clone(),
            _ => String::new(),
        },
        |t| t.task.title.clone(),
    );
    if reuse.is_none() {
        let agent = Agent {
            id: assignee,
            name: x100_core::agent::agent_name(name, &title),
        };
        events.insert(0, (Actor::Agent(me), ProjectEvent::AgentAdded(agent)));
    }
    let run = new_id(at.ctx.clock, RunId::new);
    events.push((
        Actor::Daemon,
        ProjectEvent::RunOpened(Run {
            id: run,
            agent: assignee,
            purpose: RunPurpose::Work,
            task: Some(id),
            parent: assignment.parent_run,
            continues: reuse,
        }),
    ));
    events.push(deliver(
        at.ctx.clock,
        assignee,
        InboxItem::Task { task: id },
    ));
    if !priority.is_normal() {
        events.push(task_event(
            Actor::Agent(me),
            id,
            TaskEvent::PrioritySet(priority),
        ));
    }
    let had = match task {
        Delegated::Held(held) | Delegated::Raised(held) => {
            at.state.task(*held).and_then(|t| t.size)
        }
        _ => None,
    };
    if let Some(size) = size.filter(|size| had != Some(*size)) {
        if let (Delegated::Held(held), Some(was)) = (task, had) {
            return Err(format!(
                "task {held} already has size {} from its delegator: leave `size` out, or ask \
                 the delegator to change it",
                was.words()
            ));
        }
        events.push(task_event(
            Actor::Agent(me),
            id,
            TaskEvent::SizeSet {
                size,
                why: "set when delegated".into(),
            },
        ));
    }
    let priority = match at.state.task(id) {
        Some(t) if priority.is_normal() => t.priority,
        _ => priority,
    };
    Ok(Plan {
        commit: vec![me],
        events,
        reply: Some(pending_reply(id, assignee, run, reuse, priority)),
        ..Plan::default()
    })
}

const NO_VERSION_YET: &str = "Every part you handed out is in, and the builder has no version yet, so \
     x100 held this once.";

fn first_version_first(at: &At, parent: TaskId) -> Result<(), Refusal> {
    let whole = at.state.ancestry(parent).last().copied();
    let Some((whole, since)) = whole
        .filter(|_| at.is_lead())
        .and_then(|w| Some((w, at.state.every_part_in_since(w)?)))
    else {
        return Ok(());
    };
    let held_already = at.state.actions().any(|a| {
        a.action.agent == at.id()
            && a.proposed >= since
            && a.error.as_ref().is_some_and(|e| e.contains(NO_VERSION_YET))
    });
    if held_already {
        return Ok(());
    }
    Err(format!(
        "{NO_VERSION_YET} If this builds something they asked for that is not there at all, or the \
         whole does not start or cannot do its main thing, make the same call again and it goes \
         through. Otherwise report {whole} now. Fix yourself what is broken and takes a few minutes. \
         What works and could be better goes into the report as not met: the review after your \
         report sends it back with what it finds."
    ))
}

fn held_instead(at: &At, task: &Delegated) -> Option<Delegated> {
    match task {
        Delegated::Raised(id) if at.held_task(*id).is_ok() => Some(Delegated::Held(*id)),
        _ => None,
    }
}

pub(super) fn admitted(at: &At) -> Result<(), Refusal> {
    match at.state.over_bounds(at.lease_run()) {
        Some(over) => Err(over.words()),
        None => Ok(()),
    }
}

pub(crate) fn reuse_refusal(run: RunId, why: x100_core::fold::NotReusable) -> Refusal {
    format!(
        "busy: run {run} cannot be reused, since {}. There is no queue: a fresh delegation \
         works, so call `delegate` without `reuse`",
        why.words()
    )
}

fn reused(at: &At, run: RunId, name: Option<&str>) -> Result<AgentId, Refusal> {
    if name.is_some() {
        return Err(
            "`reuse` keeps the agent of the run you reuse, and its name: leave `name` out".into(),
        );
    }
    if let Some(why) = at.state.reuse_refused(at.id(), run) {
        return Err(reuse_refusal(run, why));
    }
    at.state
        .run(run)
        .map(|r| r.run.agent)
        .ok_or_else(|| format!("there is no run {run}"))
}

fn pending_reply(
    task: TaskId,
    agent: AgentId,
    run: RunId,
    reuse: Option<RunId>,
    priority: Priority,
) -> String {
    let words = match priority {
        Priority::Normal => String::new(),
        p => format!(" at {} priority", p.name()),
    };
    let with = match reuse {
        Some(from) => format!("{agent} again, continuing run {from},"),
        None => format!("a new agent, {agent},"),
    };
    serde_json::json!({
        "task": task,
        "agent": agent,
        "run": run,
        "continues": reuse,
        "pending": true,
        "note": format!(
            "The task is Pending with {with} on run {run}{words}. It starts when that run's \
             first prompt is accepted. Wait on its report as for any task; cancel it with `task` \
             `cancel` if it is no longer needed."
        ),
    })
    .to_string()
}

pub(super) fn review(at: &At, task: TaskId, verdict: &Verdict) -> Result<Plan, Refusal> {
    let me = at.id();
    let (rec, run) = at
        .ctx
        .lease
        .filter(|_| at.review_task() == Some(task))
        .and_then(|l| Some((at.state.task(task)?, l.run)))
        .ok_or_else(|| {
            format!("you review task {task} only from the Review run x100 opened for it")
        })?;
    if at.state.run(run).is_some_and(|r| r.cannot_see.is_some()) {
        return Err(format!(
            "you told the builder you cannot see the work on task {task}, so the verdict is not \
             yours now: stop here; the builder has you look again or reviews it itself"
        ));
    }
    let (assignment, delegator) = match &rec.state {
        TaskState::InReview(a, _, ReviewState::Requested) => match a.delegator {
            Party::Agent(d) => (a.clone(), Some(d)),
            Party::Builder if matches!(verdict, Verdict::Discard { .. }) => {
                return Err(format!(
                    "task {task} is the builder's own ask, which only the builder drops: accept \
                     the work, or send it back with what is wrong"
                ));
            }
            Party::Builder => (a.clone(), None),
        },
        other => return Ok(settled(task, other)),
    };
    if at.state.owes_a_look(me, task) {
        return Err(format!(
            "look at the work first: open its pictures one at a time and put what you see in each \
             in one new `comment` on task {task}. The answer to that comment is the second half of \
             your review, and the verdict comes after it"
        ));
    }
    let mut events = vec![task_event(
        Actor::Agent(me),
        task,
        TaskEvent::Reviewed(verdict.clone()),
    )];
    let reviewed = delegator.map(|d| {
        deliver(
            at.ctx.clock,
            d,
            InboxItem::Reviewed {
                task,
                run,
                verdict: verdict.clone(),
                by: Party::Agent(me),
            },
        )
    });
    match verdict {
        Verdict::Accept => Ok(Plan {
            commit: Vec::new(),
            events,
            merge: at
                .state
                .merge_key(task)
                .and_then(|k| MergePlan::of(at.state, k)),
            ..Plan::default()
        }),
        Verdict::SendBack { effort, .. } => {
            if let Some(wanted) = effort {
                let effort = at.project.settings.effort.clamp(*wanted);
                if effort != assignment.effort {
                    events.push(task_event(
                        Actor::Daemon,
                        task,
                        TaskEvent::EffortChanged(effort),
                    ));
                }
            }
            events.push(deliver(
                at.ctx.clock,
                assignment.assignee,
                InboxItem::Task { task },
            ));
            events.extend(reviewed);
            Ok(Plan {
                commit: Vec::new(),
                events,
                ..Plan::default()
            })
        }
        Verdict::Discard { .. } => {
            events.extend(super::curate::nothing_lands(
                at.state,
                at.ctx.clock,
                task,
                &assignment,
            ));
            events.extend(reviewed);
            Ok(Plan {
                commit: Vec::new(),
                events,
                ..Plan::default()
            })
        }
    }
}

pub(super) fn cannot_see(at: &At, task: TaskId, what: &str) -> Result<Plan, Refusal> {
    let run = at
        .ctx
        .lease
        .filter(|_| at.review_task() == Some(task))
        .map(|l| l.run)
        .ok_or_else(|| {
            format!("you raise what you cannot see on task {task} only from its Review run")
        })?;
    let what = what.trim();
    if what.is_empty() {
        return Err(
            "say in `what` what you cannot see and what you tried: the builder reads it".into(),
        );
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("no task {task}"))?;
    if !matches!(rec.state, TaskState::InReview(_, _, ReviewState::Requested)) {
        return Ok(settled(task, &rec.state));
    }
    if at.state.run(run).is_some_and(|r| r.cannot_see.is_some()) {
        return Ok(Plan {
            reply: Some(
                serde_json::json!({
                    "task": task,
                    "raised": false,
                    "note": format!(
                        "The builder already holds what you cannot see. Nothing was recorded. {}",
                        super::catalogue::STOP_HERE
                    ),
                })
                .to_string(),
            ),
            ..Plan::default()
        });
    }
    let event = x100_core::run::RunEvent::CannotSee {
        what: what.to_owned(),
    };
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), ProjectEvent::Run { run, event })],
        ..Plan::default()
    })
}

fn settled(task: TaskId, state: &TaskState) -> Plan {
    let now = match state {
        TaskState::InReview(_, _, ReviewState::Approved) => "it is approved and x100 is merging it",
        TaskState::InReview(_, _, ReviewState::ChangesRequested(_)) => {
            "it is back with its assignee"
        }
        TaskState::Done(..) | TaskState::PersonDone { .. } => "it is done",
        TaskState::Cancelled(..) => "it was cancelled",
        _ => "it is not waiting for a review",
    };
    Plan {
        reply: Some(
            serde_json::json!({
                "task": task,
                "reviewed": false,
                "state": state.name(),
                "note": format!("Your review is over: {now}. Nothing was recorded."),
            })
            .to_string(),
        ),
        ..Plan::default()
    }
}

pub(crate) fn review_opened(state: &ProjectState, clock: &dyn Clock, task: TaskId) -> Events {
    let (agent, run) = (new_id(clock, AgentId::new), new_id(clock, RunId::new));
    let Some((reviewer, run)) = state.review_opening(task, agent, run) else {
        return Vec::new();
    };
    vec![
        (Actor::Daemon, ProjectEvent::AgentAdded(reviewer)),
        (Actor::Daemon, ProjectEvent::RunOpened(run)),
        deliver(clock, agent, InboxItem::Report { task }),
    ]
}

#[derive(Clone, PartialEq, Eq)]
struct Said {
    post: Option<x100_core::tool::TaskPost>,
    outcome: AgentOutcome,
    summary: String,
    coverage: Vec<Covered>,
    no_evidence: Option<String>,
    evidence: Vec<EvidenceDraft>,
}

impl Said {
    fn new(
        outcome: &AgentOutcome,
        summary: &str,
        coverage: &[Covered],
        no_evidence: Option<&str>,
        evidence: &[EvidenceDraft],
        post: Option<&x100_core::tool::TaskPost>,
    ) -> Said {
        Said {
            post: post.cloned(),
            outcome: outcome.clone(),
            summary: summary.trim().to_owned(),
            coverage: coverage.to_vec(),
            no_evidence: no_evidence
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_owned),
            evidence: evidence.to_vec(),
        }
    }

    fn of(call: &ToolCall, task: TaskId) -> Option<Said> {
        match call {
            ToolCall::Report {
                post,
                task: t,
                outcome,
                summary,
                no_evidence,
                evidence,
                coverage,
            } if *t == task => Some(Said::new(
                outcome,
                summary,
                coverage,
                no_evidence.as_deref(),
                evidence,
                post.as_deref(),
            )),
            _ => None,
        }
    }
}

fn recorded_report(at: &At, task: TaskId) -> Option<Said> {
    at.state
        .actions()
        .filter(|r| {
            r.action.agent == at.id()
                && matches!(
                    r.state,
                    x100_core::action::ActionState::Allowed
                        | x100_core::action::ActionState::CarriedOut
                        | x100_core::action::ActionState::Approved
                )
        })
        .filter_map(|r| match &r.action.request {
            x100_core::action::Request::Tool { call, .. } => {
                Said::of(call, task).map(|said| (r.proposed, r.action.id, said))
            }
            _ => None,
        })
        .max_by_key(|(at, id, _)| (*at, *id))
        .map(|(_, _, said)| said)
}

fn already_reported(at: &At, task: TaskId, said: Said) -> Option<Result<Plan, Refusal>> {
    let rec = at.state.task(task)?;
    let (a, report) = match &rec.state {
        TaskState::InReview(a, r, ReviewState::Requested | ReviewState::Approved) => (a, r),
        TaskState::Done(a, r) => (a, r),
        _ => return None,
    };
    if a.assignee != at.id() {
        return None;
    }
    let same = match recorded_report(at, task) {
        Some(recorded) => recorded == said,
        None => {
            let same_outcome = match (&said.outcome, &report.outcome) {
                (AgentOutcome::Completed, Outcome::Completed) => true,
                (
                    AgentOutcome::Failed { reason },
                    Outcome::Failed(TaskFailure::Assignee { reason: r }),
                ) => reason == r,
                _ => false,
            };
            same_outcome
                && report.summary.trim() == said.summary
                && report.coverage == said.coverage
                && said.no_evidence.is_none()
                && said.evidence.is_empty()
        }
    };
    let state = rec.state.name();
    if same {
        return Some(Ok(Plan {
            reply: Some(
                serde_json::json!({
                    "task": task,
                    "state": state,
                    "already": "reported",
                    "note": format!(
                        "Task {task} is {state} with this report: it was recorded already, and \
                         nothing was sent or merged again."
                    ),
                })
                .to_string(),
            ),
            ..Plan::default()
        }));
    }
    if failed_builder_task(at, task).is_some() {
        return None;
    }
    Some(Err(format!(
        "task {task} is {state} with a report that differs from this one in its outcome, summary, \
         coverage, evidence or reason for none: the report you made stands for this round and \
         nothing was changed. To add to it, `comment` on the task (your delegator is told), \
         or wait for a review; if it is sent back, report again then"
    )))
}

pub(super) fn failed_builder_task(at: &At, task: TaskId) -> Option<Assignment> {
    let rec = at.state.task(task)?;
    if at.state.reflection_of(task).is_some() {
        return None;
    }
    match &rec.state {
        TaskState::InReview(a, r, ReviewState::Requested)
            if a.delegator == Party::Builder
                && a.assignee == at.id()
                && matches!(r.outcome, Outcome::Failed(_)) =>
        {
            Some(a.clone())
        }
        _ => None,
    }
}

fn done_refusal(at: &At, task: TaskId) -> Option<Refusal> {
    let rec = at.state.task(task)?;
    let TaskState::Done(..) = rec.state else {
        return None;
    };
    let done = match &rec.merged {
        Some(c) => format!(
            "done and merged on main at {}: no report follows a merge, so there is nothing to \
             report",
            &c.0[..c.0.len().min(10)]
        ),
        None => "done: there is nothing to report".to_owned(),
    };
    let tell = match at.is_lead() {
        true => "To tell the builder, write it",
        false => "To tell your delegator anything more, `comment` on the task",
    };
    Some(format!("task {task} is {done}. {tell}."))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn report(
    at: &At,
    task: TaskId,
    outcome: &AgentOutcome,
    summary: &str,
    no_evidence: Option<&str>,
    evidence: &[EvidenceDraft],
    coverage: &[Covered],
    post: Option<&x100_core::tool::TaskPost>,
) -> Result<Plan, Refusal> {
    let said = Said::new(outcome, summary, coverage, no_evidence, evidence, post);
    if let Some(done) = already_reported(at, task, said) {
        return done;
    }
    if let Some(done) = done_refusal(at, task) {
        return Err(done);
    }
    let mut pre_events = Vec::new();
    let mut drafts = evidence.to_vec();
    if let Some(post) = post {
        drafts.extend(crate::comments::attached_evidence(
            at.state,
            &post.attachments,
            post.contains_evidence,
            *outcome == AgentOutcome::Completed,
        ));
    }
    let extra_files = recording_files(&drafts);
    if post.is_some() || !drafts.is_empty() {
        let delegator = match at.held_task(task) {
            Ok(a) => a.delegator,
            Err(refusal) => match failed_builder_task(at, task) {
                Some(a) => a.delegator,
                None => return Err(refusal),
            },
        };
        let exclude = match delegator {
            Party::Agent(d) => Some(d),
            Party::Builder => None,
        };
        let comment_body = if summary.trim().is_empty() {
            "Submitted evidence for review."
        } else {
            summary
        };
        let (_, _, events) = crate::comments::comment_with_options(
            at.state,
            at.ctx.clock,
            Party::Agent(at.id()),
            CommentTarget::Task(task),
            comment_body,
            post.and_then(|p| p.in_reply_to),
            None,
            post.map_or(&[], |p| p.attachments.as_slice()),
            post.map_or(&[], |p| p.mentions.as_slice()),
            &drafts,
            false,
            exclude,
        )?;
        pre_events = events;
    }
    report_with_prefix(
        at,
        task,
        outcome,
        summary,
        no_evidence,
        &extra_files,
        coverage,
        pre_events,
    )
}

fn recording_files(evidence: &[EvidenceDraft]) -> Vec<FileId> {
    evidence
        .iter()
        .filter_map(|e| match (&e.kind, e.file) {
            (EvidenceKind::BrowserRecording { .. }, Some(f)) => Some(f),
            _ => None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn report_with_prefix(
    at: &At,
    task: TaskId,
    outcome: &AgentOutcome,
    summary: &str,
    no_evidence: Option<&str>,
    extra_recordings: &[FileId],
    coverage: &[Covered],
    mut events: Events,
) -> Result<Plan, Refusal> {
    let me = at.id();
    let (assignment, resumed) = match at.held_task(task) {
        Ok(a) => (a, false),
        Err(refusal) => match failed_builder_task(at, task) {
            Some(a) => (a, true),
            None => return Err(refusal),
        },
    };
    let outcome = match outcome {
        AgentOutcome::Completed => Outcome::Completed,
        AgentOutcome::Failed { reason } => Outcome::Failed(TaskFailure::Assignee {
            reason: reason.clone(),
        }),
    };
    let completed = outcome == Outcome::Completed;
    if completed && let Some(t) = at.state.merging_into(me) {
        return Err(merging_words(at.state, t));
    }
    if completed {
        let open = open_below(at.state, task);
        if !open.is_empty() {
            return Err(open_below_words(at.state, me, task, &open));
        }
    }
    let shown = super::evidence::shown(
        at,
        task,
        &outcome,
        at.ctx.pages,
        no_evidence,
        extra_recordings,
    )?;
    if completed && at.state.reflection_of(task).is_none() {
        super::coverage::check(at.state, task, coverage, at.ctx.spec_texts)?;
    }
    let report = Report {
        outcome,
        summary: summary.to_owned(),
        shown,
        coverage: coverage.to_vec(),
        change: None,
    };
    if resumed {
        events.push(task_event(
            Actor::Agent(me),
            task,
            TaskEvent::Reviewed(Verdict::SendBack {
                note: "Resumed by the project lead for a new report.".into(),
                effort: None,
            }),
        ));
    }
    events.push(task_event(
        Actor::Agent(me),
        task,
        TaskEvent::Reported(report),
    ));
    let mut merge = None;
    match assignment.delegator {
        _ if at.state.reflection_of(task).is_some() => {
            events.push(task_event(Actor::Daemon, task, TaskEvent::Closed));
        }
        Party::Builder if completed && at.state.wants_final_review(task) => {
            events.extend(review_opened(at.state, at.ctx.clock, task));
        }
        Party::Agent(_) if !completed || !at.state.lands_without_a_review_of_its_own(task) => {
            events.extend(review_opened(at.state, at.ctx.clock, task));
        }
        Party::Agent(_) | Party::Builder if completed => {
            events.push(task_event(
                Actor::Daemon,
                task,
                TaskEvent::Reviewed(Verdict::Accept),
            ));
            merge = at
                .state
                .merge_key(task)
                .and_then(|k| MergePlan::of(at.state, k));
        }
        Party::Agent(_) | Party::Builder => {}
    }
    Ok(Plan {
        commit: vec![me],
        events,
        merge,
        ..Plan::default()
    })
}

fn merging_words(state: &ProjectState, t: TaskId) -> String {
    let title = state
        .task(t)
        .map_or(String::new(), |r| r.task.title.clone());
    let stage = state.task_merge(t).map(|v| v.stage());
    let why = match stage {
        Some(MergeStage::Held) => "its landing waits for the builder's review",
        Some(MergeStage::Checking) => "the project's check command runs on its landing first",
        Some(MergeStage::CheckStuck) => {
            "its check could not run, and the builder decides whether to run it again"
        }
        _ => "it is still landing on main",
    };
    format!(
        "the work of task {t} ({title}), which you accepted, is not on main yet: {why}. \
         Your report would go up without it. `wait` until your inbox says it has landed, \
         then report; if it goes back to its assignee instead, you are told why, and you review \
         its next report as before."
    )
}

fn open_below(state: &ProjectState, task: TaskId) -> Vec<TaskId> {
    let mut open = Vec::new();
    let mut next: Vec<TaskId> = state
        .task(task)
        .map_or_else(Vec::new, |r| r.children.clone());
    next.reverse();
    while let Some(t) = next.pop() {
        let Some(rec) = state.task(t) else { continue };
        match rec.state {
            TaskState::Pending(_) | TaskState::InProgress(_) | TaskState::InReview(..) => {
                open.push(t)
            }
            _ => next.extend(rec.children.iter().rev().copied()),
        }
    }
    open
}

fn open_below_words(state: &ProjectState, me: AgentId, task: TaskId, open: &[TaskId]) -> String {
    let who = |a: AgentId| match state.agent(a) {
        Some(r) => format!("{a} ({})", r.name),
        None => a.to_string(),
    };
    let lines: Vec<String> = open
        .iter()
        .filter_map(|t| state.task(*t).map(|r| (t, r)))
        .map(|(t, r)| {
            let name = format!("T-{:03} {t} ({})", r.seq + 1, r.task.title);
            match &r.state {
                TaskState::InReview(a, _, ReviewState::Requested)
                    if a.delegator == Party::Agent(me) =>
                {
                    format!(
                        "- {name}, reported by {}: review it with `review`",
                        who(a.assignee)
                    )
                }
                TaskState::InReview(a, _, ReviewState::ChangesRequested(_)) => format!(
                    "- {name}, changes requested of {}: its next report reaches your inbox, \
                     so `wait` for it",
                    who(a.assignee)
                ),
                TaskState::InReview(a, ..) => format!(
                    "- {name}, reported by {}: {} reviews it",
                    who(a.assignee),
                    match a.delegator {
                        Party::Agent(d) => who(d),
                        Party::Builder => "the builder".into(),
                    }
                ),
                TaskState::InProgress(a) => format!(
                    "- {name}, in progress with {}: its report reaches your inbox, so `wait` \
                     for it",
                    who(a.assignee)
                ),
                TaskState::Pending(a) => format!(
                    "- {name}, Pending with {} until its prompt is accepted: its report reaches \
                     your inbox, so `wait` for it, or cancel it with `task` `cancel`",
                    who(a.assignee)
                ),
                _ => format!("- {name}"),
            }
        })
        .collect();
    let title = state
        .task(task)
        .map_or(String::new(), |r| r.task.title.clone());
    format!(
        "task {task} ({title}) still has work delegated under it that is not in: a completed \
         report now would mark it done without that work.\n{}\nReport it once each of these \
         is accepted or discarded. If the task cannot be done, report it failed.",
        lines.join("\n")
    )
}

fn handed_on(at: &At, task: TaskId) -> Result<(), Refusal> {
    at.held_task(task)?;
    if at.state.reflection_of(task).is_some() {
        return Err(REFLECTION_DELEGATES_NOTHING.into());
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    if !rec.children.is_empty() {
        return Err(format!(
            "task {task} has tasks under it, so it is not handed on whole: delegate its parts \
             with `new` or `raised`, and report it yourself once they are in"
        ));
    }
    Ok(())
}

pub(super) fn delegated_parent(at: &At, parent: Option<TaskId>) -> Result<TaskId, Refusal> {
    let me = at.id();
    if let Some(p) = parent {
        let rec = crate::tree::parent_task(at.state, p)?;
        if at
            .state
            .ancestry(p)
            .iter()
            .any(|t| at.state.reflection_of(*t).is_some())
        {
            return Err(REFLECTION_DELEGATES_NOTHING.into());
        }
        if !at.state.holds_branch(me, p) {
            return Err(format!(
                "task {p} ({}) is not part of a task you hold. Delegated work is a part of your \
                 own: name as `parent` a task you hold, or a planned one under it. {}",
                rec.task.title,
                held(at)
            ));
        }
        return Ok(p);
    }
    if let Some(t) = at.lease_task()
        && at.me.open_tasks.contains(&t)
        && at.state.reflection_of(t).is_none()
    {
        return Ok(t);
    }
    let work: Vec<TaskId> = at
        .me
        .open_tasks
        .iter()
        .copied()
        .filter(|t| at.state.reflection_of(*t).is_none())
        .filter(|t| !at.state.is_a_landing_of(me, *t))
        .collect();
    match work.as_slice() {
        [one] => Ok(*one),
        [] if work.len() < at.me.open_tasks.len() => Err(REFLECTION_DELEGATES_NOTHING.into()),
        [] if at.is_lead() => Err(
            "You hold no task, and delegated work is always part of the \
             task it serves. Open the work first: `task` `raise` at the top of the tree, linked \
             with `specs` to the spec headings it is for while the project has a spec file. It \
             is Pending with you at once: delegate its parts under it."
                .into(),
        ),
        [] => Err(
            "You hold no task, and delegated work is always part of the task it \
             serves, so you have nothing to delegate from."
                .into(),
        ),
        _ => Err(format!(
            "You hold more than one task: name the one this is part of in `parent`. {}",
            held(at)
        )),
    }
}

const REFLECTION_DELEGATES_NOTHING: &str = "A reflection changes notes and skills, never the \
     product, and merges nothing, so no work goes under it: propose what should change with \
     `propose_change`. Work on the product goes under the task it belongs to: `task` `raise` at \
     the top of the tree, which is Pending with you at once.";

fn held(at: &At) -> String {
    let tasks: Vec<String> = at
        .me
        .open_tasks
        .iter()
        .filter_map(|t| at.state.task(*t))
        .map(|t| format!("{} ({})", t.task.id, t.task.title))
        .collect();
    if tasks.is_empty() {
        "You hold none now.".into()
    } else {
        format!("You hold: {}.", tasks.join(", "))
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn raise(
    at: &At,
    title: &str,
    ask: &str,
    part: &Option<String>,
    attachments: &[FileId],
    parent: Option<TaskId>,
    specs: &[SpecLink],
    codebases: &[x100_core::id::CodebaseId],
    size: Option<Size>,
) -> Result<Plan, Refusal> {
    if title.trim().is_empty() {
        return Err("a task needs a title".into());
    }
    at.files_exist(attachments)?;
    for cid in codebases {
        if at.state.codebase(*cid).is_none() {
            return Err(format!("there is no codebase {cid}"));
        }
    }
    let parent = crate::tree::raised(at.state, at.id(), parent, &at.unlinked_specs(specs)?)?;
    if !specs.is_empty() {
        at.specs(specs)?;
    }
    let task = Task {
        id: new_id(at.ctx.clock, TaskId::new),
        title: title.to_owned(),
        ask: ask.to_owned(),
        part: part.clone(),
        conversation: at.conversation(),
        raised_by: Party::Agent(at.id()),
        attachments: attachments.to_vec(),
        parent,
        specs: specs.to_vec(),
        codebases: codebases.to_vec(),
    };
    let id = task.id;
    let lead = at.state.project().map(|p| p.lead);
    let opening = match lead.filter(|_| at.state.builders_work(parent)) {
        Some(lead) => crate::builder::the_leads(at.state, lead),
        None => Opening::Raised,
    };
    let mut events = vec![(
        Actor::Agent(at.id()),
        ProjectEvent::TaskOpened { task, opening },
    )];
    if let Some(size) = size {
        events.push(task_event(
            Actor::Agent(at.id()),
            id,
            TaskEvent::SizeSet {
                size,
                why: "set when raised".into(),
            },
        ));
    }
    if let Some(owner) = parent.and(at.state.hands_out(parent))
        && owner != at.id()
    {
        events.push(deliver(at.ctx.clock, owner, InboxItem::Raised { task: id }));
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

pub(super) fn set_size(at: &At, task: TaskId, size: Size, why: &str) -> Result<Plan, Refusal> {
    let why = why.trim();
    if why.is_empty() {
        return Err("say why the size changes in `why`: it shows in the task's timeline".into());
    }
    at.state.size_authority(task, Actor::Agent(at.id()))?;
    if let Some(was) = at.state.task(task).and_then(|t| t.size)
        && was == size
    {
        return Err(format!(
            "task {task} already has size {}: nothing to change",
            size.words()
        ));
    }
    Ok(Plan {
        events: vec![task_event(
            Actor::Agent(at.id()),
            task,
            TaskEvent::SizeSet {
                size,
                why: why.to_owned(),
            },
        )],
        ..Plan::default()
    })
}

fn late_note(
    at: &At,
    task: TaskId,
    progress: Option<&Progress>,
    effort: Option<Effort>,
    relinks: bool,
) -> Option<Result<Plan, Refusal>> {
    let progress = progress?;
    let rec = at.state.task(task)?;
    let a = rec.state.assignment()?;
    if failed_builder_task(at, task).is_some() {
        return None;
    }
    let mine = a.chain().any(|a| a.assignee == at.id());
    if (!mine && !at.observes_task(task))
        || effort.is_some()
        || relinks
        || matches!(
            rec.state,
            TaskState::Pending(_) | TaskState::InProgress(_) | TaskState::Open
        )
        || matches!(
            &rec.state,
            TaskState::InReview(_, _, ReviewState::ChangesRequested(_))
        )
    {
        return None;
    }
    let done = progress
        .done
        .map_or(String::new(), |d| format!(" ({}% done)", d.value()));
    let body = format!("Progress note{done}: {}", progress.note.trim());
    Some(
        crate::comments::comment(
            at.state,
            at.ctx.clock,
            Party::Agent(at.id()),
            CommentTarget::Task(task),
            &body,
            None,
            None,
            &[],
            &[],
        )
        .map(|(comment, _, events)| Plan {
            events,
            reply: Some(
                serde_json::json!({
                    "task": task,
                    "state": rec.state.name(),
                    "comment": comment,
                    "note": format!(
                        "Task {task} is {}: you no longer hold it, so your note went on its \
                         thread as a comment, and nothing about the task changed.",
                        rec.state.name()
                    ),
                })
                .to_string(),
            ),
            ..Plan::default()
        }),
    )
}

pub(super) fn update(
    at: &At,
    task: TaskId,
    progress: Option<&Progress>,
    effort: Option<Effort>,
    specs: Option<&[SpecLink]>,
) -> Result<Plan, Refusal> {
    if progress.is_none() && effort.is_none() && specs.is_none() {
        return Err(
            "nothing to update: set `progress` (with `done`), `effort` or `specs`, or use `comment` \
             for a text note on the task"
                .into(),
        );
    }
    if let Some(a) = failed_builder_task(at, task) {
        return resumed(task, &a, progress);
    }
    let relinks = specs.is_some() && effort.is_none();
    let text_only =
        effort.is_none() && specs.is_none() && progress.is_some_and(|p| p.done.is_none());
    let (assignment, holder) = match at.held_task(task) {
        Ok(assignment) => (Some(assignment), true),
        Err(refusal) => {
            let rec = at.state.task(task);
            let handed_on = rec
                .and_then(|rec| rec.state.assignment())
                .filter(|a| a.handed_on_by(at.id()));
            match handed_on {
                Some(a) if relinks => (Some(a.clone()), false),
                _ if relinks
                    && rec.is_some_and(|r| {
                        matches!(r.state, TaskState::Open)
                            && (r.task.raised_by == Party::Agent(at.id()) || at.is_lead())
                    }) =>
                {
                    (None, false)
                }
                _ => return late_note(at, task, progress, effort, relinks).unwrap_or(Err(refusal)),
            }
        }
    };
    if text_only && let Some(p) = progress {
        return crate::comments::comment_with_options(
            at.state,
            at.ctx.clock,
            Party::Agent(at.id()),
            CommentTarget::Task(task),
            &p.note,
            None,
            None,
            &[],
            &[],
            &[],
            at.ctx.suppress_comment_wake,
            None,
        )
        .map(|(_, _, events)| Plan {
            events,
            ..Plan::default()
        });
    }
    let mut events = Vec::new();
    if holder && let Some(progress) = progress {
        events.push(task_event(
            Actor::Agent(at.id()),
            task,
            TaskEvent::ProgressNoted(progress.clone()),
        ));
    }
    if let Some(wanted) = effort {
        let effort = at.project.settings.effort.clamp(wanted);
        if assignment.as_ref().is_some_and(|a| effort != a.effort) {
            events.push(task_event(
                Actor::Daemon,
                task,
                TaskEvent::EffortChanged(effort),
            ));
        }
    }
    if let Some(links) = specs {
        events.extend(relinked(at, task, links)?);
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

fn resumed(task: TaskId, a: &Assignment, progress: Option<&Progress>) -> Result<Plan, Refusal> {
    let progress = progress.ok_or_else(|| {
        format!(
            "task {task} failed and is In review: resume it with `progress`, saying what you do \
             next, or `report` it again"
        )
    })?;
    let by = Actor::Agent(a.assignee);
    let send_back = Verdict::SendBack {
        note: "Resumed by the project lead.".into(),
        effort: None,
    };
    Ok(Plan {
        events: vec![
            task_event(by, task, TaskEvent::Reviewed(send_back)),
            task_event(by, task, TaskEvent::ProgressNoted(progress.clone())),
        ],
        ..Plan::default()
    })
}

fn relinked(
    at: &At,
    task: TaskId,
    links: &[SpecLink],
) -> Result<Option<(Actor, ProjectEvent)>, Refusal> {
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    let added: Vec<SpecLink> = links
        .iter()
        .filter(|l| !rec.task.specs.contains(l))
        .cloned()
        .collect();
    at.specs(&added)?;
    let top = rec.task.parent.is_none() && at.state.reflection_of(task).is_none();
    if top && links.is_empty() && !rec.task.specs.is_empty() {
        return Err(
            "a task at the top of the tree stays linked to at least one spec heading: pass at \
             least one `path#anchor` in `specs`"
                .into(),
        );
    }
    Ok((links != rec.task.specs.as_slice()).then(|| {
        task_event(
            Actor::Agent(at.id()),
            task,
            TaskEvent::SpecsSet(links.to_vec()),
        )
    }))
}

pub(crate) fn merged(
    state: &ProjectState,
    clock: &dyn Clock,
    plan: &MergePlan,
    merge: ActionId,
    outcome: Result<x100_core::git::CommitId, (ChangesBy, String)>,
) -> Events {
    let Some(task) = plan.task else {
        return Vec::new();
    };
    let (by, conflict) = match outcome {
        Ok(commit) => {
            let mut events = vec![
                task_event(
                    Actor::Daemon,
                    task,
                    TaskEvent::Merged {
                        commit: commit.clone(),
                    },
                ),
                gate::finished(merge, None),
            ];
            for b in state
                .task_branches(task)
                .filter(|b| b.status == x100_core::codebase::BranchStatus::Active)
            {
                events.push((
                    Actor::Daemon,
                    ProjectEvent::BranchUpdated {
                        branch: b.id,
                        head: if b.worker == plan.from {
                            commit.clone()
                        } else {
                            b.head.clone()
                        },
                        status: Some(x100_core::codebase::BranchStatus::Merged),
                    },
                ));
            }
            if let Some((parent, holder)) = last_child_in(state, task)
                && holder != plan.by
            {
                events.push(deliver(clock, holder, InboxItem::Task { task: parent }));
            }
            let reviewed = state.reviewed_by_x100(task);
            if let Some(of) = reviewed {
                let nothing = state.task(task).is_some_and(|t| {
                    t.send_backs == 0 && matches!(t.verdict_by, Some(Party::Agent(_)))
                });
                if nothing {
                    events.push((Actor::Daemon, nothing_found(state, clock, task, of)));
                }
            } else if let Some(run) = state
                .review_run_on(task)
                .filter(|_| state.reviews_of_latest_report(task) > 0)
            {
                events.push(deliver(
                    clock,
                    plan.by,
                    InboxItem::Reviewed {
                        task,
                        run: run.run.id,
                        verdict: Verdict::Accept,
                        by: decided_by(state, task, run),
                    },
                ));
            } else if !plan.builders && plan.by != plan.from {
                events.push(deliver(clock, plan.by, InboxItem::Landed { task }));
            }
            if state.wants_review_after(task) {
                events.extend(review_after(state, clock, task, &events));
            } else if plan.builders {
                let accepted = reviewed.unwrap_or(task);
                let reflection = crate::reflect::started(state, clock, &events, |_| {
                    Some(x100_core::signal::Trigger::Accepted { task: accepted })
                });
                events.extend(reflection);
            }
            return events;
        }
        Err(error) => error,
    };
    let assignee = state
        .task(task)
        .and_then(|t| t.state.assignment())
        .map_or(plan.from, |a| a.assignee);
    vec![
        task_event(
            Actor::Daemon,
            task,
            TaskEvent::MergeFailed {
                conflict: conflict.clone(),
                by,
            },
        ),
        gate::finished(merge, Some(conflict)),
        deliver(clock, assignee, InboxItem::Task { task }),
    ]
}

fn code_of(state: &ProjectState, task: TaskId) -> String {
    x100_core::task_search::number_of(state, task)
        .map_or_else(|| task.to_string(), x100_core::task::task_code)
}

fn nothing_found(
    state: &ProjectState,
    clock: &dyn Clock,
    review: TaskId,
    of: TaskId,
) -> ProjectEvent {
    let since: Vec<&str> = state
        .subtasks(review)
        .filter(|t| !matches!(t.state, TaskState::Cancelled(..)))
        .map(|t| t.task.title.as_str())
        .collect();
    let since = match since.as_slice() {
        [] => String::new(),
        some => format!(
            " After its report the lead also worked on: {}.",
            some.join("; ")
        ),
    };
    let mut message = x100_core::message::Message::new(
        new_id(clock, x100_core::id::MessageId::new),
        x100_core::message::Route::DaemonToBuilder,
        format!(
            "The review of {} is done. It found nothing to fix.{since}",
            code_of(state, of)
        ),
    );
    message.thread = state.task(of).and_then(|t| t.task.conversation);
    ProjectEvent::MessageSent(message)
}

fn review_after(state: &ProjectState, clock: &dyn Clock, of: TaskId, landed: &Events) -> Events {
    let (Some(lead), Some(done)) = (state.project().map(|p| p.lead), state.task(of)) else {
        return Vec::new();
    };
    let Some(report) = done.state.report().cloned() else {
        return Vec::new();
    };
    let given = Assignment::new(Party::Builder, lead, crate::builder::builder_effort(state));
    let id = new_id(clock, TaskId::new);
    let opened = vec![
        (
            Actor::Daemon,
            ProjectEvent::TaskOpened {
                task: Task {
                    id,
                    title: format!("Review of {}: {}", code_of(state, of), done.task.title),
                    parent: Some(of),
                    ..done.task.clone()
                },
                opening: Opening::ReviewOf { task: of, given },
            },
        ),
        task_event(
            Actor::Agent(lead),
            id,
            TaskEvent::Reported(Report {
                change: None,
                ..report
            }),
        ),
    ];
    let pending: Events = landed.iter().chain(&opened).cloned().collect();
    let Some(after) = crate::reflect::folded(state, &pending, clock) else {
        return Vec::new();
    };
    let review = review_opened(&after, clock, id);
    opened.into_iter().chain(review).collect()
}

fn decided_by(state: &ProjectState, task: TaskId, review: &x100_core::fold::RunRecord) -> Party {
    let by = state.task(task).and_then(|t| t.verdict_by);
    by.unwrap_or(match review.cannot_see {
        Some(_) => Party::Builder,
        None => Party::Agent(review.run.agent),
    })
}

fn last_child_in(state: &ProjectState, task: TaskId) -> Option<(TaskId, AgentId)> {
    let parent = state.task(task)?.task.parent?;
    let rec = state.task(parent)?;
    let holder = rec.state.worked_by()?;
    rec.children
        .iter()
        .filter(|c| **c != task)
        .all(|c| state.task(*c).is_none_or(|r| r.state.is_finished()))
        .then_some((parent, holder))
}

pub(crate) fn report_failed(
    state: &ProjectState,
    clock: &dyn Clock,
    task: TaskId,
    failure: TaskFailure,
    summary: String,
) -> Events {
    let Some(a) = state
        .task(task)
        .filter(|t| matches!(t.state, TaskState::Pending(_)) || t.state.worked_by().is_some())
        .and_then(|t| t.state.assignment())
    else {
        return Vec::new();
    };
    let report = Report {
        outcome: Outcome::Failed(failure),
        summary,
        shown: Shown::Nothing,
        coverage: Vec::new(),
        change: None,
    };
    let mut events = vec![task_event(Actor::Daemon, task, TaskEvent::Reported(report))];
    if state.reflection_of(task).is_some() {
        events.push(task_event(Actor::Daemon, task, TaskEvent::Closed));
    } else if let Party::Agent(_) = a.delegator {
        events.extend(review_opened(state, clock, task));
    }
    events
}
