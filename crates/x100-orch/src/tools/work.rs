use x100_core::agent::{Agent, Position};
use x100_core::capacity::Priority;
use x100_core::comment::Target as CommentTarget;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceDraft, EvidenceKind, Shown};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::harness::ModelChoice;
use x100_core::id::{ActionId, AgentId, FileId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::size::Size;
use x100_core::spec::SpecPart;
use x100_core::task::{
    Assignment, ChangesBy, Covered, Opening, Outcome, Progress, Report, ReviewState, Task,
    TaskEvent, TaskFailure, TaskState, Verdict,
};
use x100_core::time::Clock;
use x100_core::tool::{AgentOutcome, Delegated, Delegatee, ToolCall};

use super::{At, MergePlan, Plan, Refusal, who};
use crate::ctx::Events;
use crate::gate;
use crate::ids::new_id;
use crate::settle::deliver;

fn task_event(by: Actor, task: TaskId, event: TaskEvent) -> (Actor, ProjectEvent) {
    (by, ProjectEvent::Task { task, event })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn delegate(
    at: &At,
    to: &Delegatee,
    task: &Delegated,
    effort: Effort,
    priority: Priority,
    size: Option<Size>,
    models: &[ModelChoice],
    fresh: bool,
) -> Result<Plan, Refusal> {
    let me = at.id();
    let team = &at.project.team;
    let mut events = Vec::new();
    let (assignee, range) = match to {
        Delegatee::Child(a) => {
            at.live_agent(*a)?;
            if *a == me {
                return Err("a worker does not delegate to itself".into());
            }
            if !at.is_my_child(*a) {
                return Err(format!(
                    "{} is not one of your workers: delegate to your own workers or start a new \
                     worker; coordinate with peers via comments on a task thread",
                    who(at.state, Party::Agent(*a))
                ));
            }
            (*a, team.effort(*a).ok_or("the worker has no effort range")?)
        }
        Delegatee::NewWorker {
            role,
            charter,
            effort: own,
            manager,
            max_concurrency,
        } => {
            if role.trim().is_empty() {
                return Err("a new worker needs a role".into());
            }
            if own.is_some() && !at.is_ceo() {
                return Err(
                    "leave `effort` out. The project lead sets a worker's range with `set_effort`"
                        .into(),
                );
            }
            let own = super::team::worker_effort(*own, *manager);
            let max_concurrency = max_concurrency.unwrap_or(1);
            if max_concurrency == 0 {
                return Err("`max_concurrency` must be at least 1".into());
            }
            let id = new_id(at.ctx.clock, AgentId::new);
            let agent = Agent {
                id,
                role: role.clone(),
                charter: charter.clone(),
                position: Position::Worker {
                    parent: me,
                    effort: own,
                    manager: *manager,
                    budget: None,
                },
                appearance: at.child_look(&[]),
                max_concurrency,
            };
            events.push((Actor::Agent(me), ProjectEvent::AgentAdded(agent)));
            let effective_range = match own {
                Some(r) => r,
                None => team.effort(me).ok_or("you have no effort range")?,
            };
            (id, effective_range)
        }
    };
    let mut assignment = Assignment::new(Party::Agent(me), assignee, range.clamp(effort));
    assignment.models = super::team::validate_models(at, models, range)?;
    assignment.parent_tier = at.driver_tier();
    assignment.parent_run = at
        .ctx
        .driver
        .and_then(|d| at.state.driver(d))
        .map(|r| r.driver.run);
    assignment.fresh = fresh;
    let given = TaskEvent::Delegated;
    let id = match task {
        Delegated::New {
            title,
            ask,
            attachments,
            parent,
            spec_links,
            spec_ids,
            codebases,
        } => {
            if title.trim().is_empty() {
                return Err("a task needs a title".into());
            }
            at.files_exist(attachments)?;
            let spec_ids = &crate::tree::resolve_spec_refs(at.state, spec_ids)?;
            for cid in codebases {
                if at.state.codebase(*cid).is_none() {
                    return Err(format!("there is no codebase {cid}"));
                }
            }
            let parent = delegated_parent(at, *parent)?;
            events.extend(started_by(at, parent));
            let links = crate::tree::spec_parts(at.state, spec_links)?;
            let (serves, also_serves) = Task::split_links(links);
            let id = new_id(at.ctx.clock, TaskId::new);
            let task = Task {
                id,
                title: title.clone(),
                ask: ask.clone(),
                part: None,
                raised_by: Party::Agent(me),
                attachments: attachments.clone(),
                parent: Some(parent),
                serves,
                also_serves,
                spec_ids: spec_ids.clone(),
                codebases: codebases.clone(),
            };
            events.push((
                Actor::Agent(me),
                ProjectEvent::TaskOpened {
                    task,
                    opening: Opening::Delegated(assignment),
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
                None if at.is_ceo() && raised.builder_request_id.is_some() => {}
                None if at.is_ceo() => {
                    return Err(format!(
                        "task {id} is at the top of the tree, which is the builder's work: take \
                         it up yourself with `start_task`, then delegate its parts to your leads"
                    ));
                }
                Some(p) if at.state.holds_branch(me, p) => events.extend(started_by(at, p)),
                _ => {
                    return Err(format!(
                        "task {id} is not part of a task you hold: you delegate only parts of \
                         your own work. Its owner, who holds the task above it, hands it out"
                    ));
                }
            }
            events.push(task_event(Actor::Agent(me), *id, given(assignment)));
            *id
        }
        Delegated::Held(id) => {
            handed_on(at, *id)?;
            events.push(task_event(Actor::Agent(me), *id, given(assignment)));
            *id
        }
    };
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
        reply: Some(pending_reply(at.state, id, assignee, priority)),
        ..Plan::default()
    })
}

fn started_by(at: &At, task: TaskId) -> Option<(Actor, ProjectEvent)> {
    let rec = at.state.task(task)?;
    matches!(&rec.state, TaskState::Pending(a) if a.assignee == at.id())
        .then(|| task_event(Actor::Agent(at.id()), task, TaskEvent::Started))
}

fn pending_reply(state: &ProjectState, task: TaskId, agent: AgentId, priority: Priority) -> String {
    let place = 1 + state
        .queue(agent)
        .iter()
        .filter(|t| state.task(**t).is_some_and(|r| r.priority >= priority))
        .count();
    let slots = state.slots(agent).map(|s| s.words()).unwrap_or_default();
    let role = state.agent(agent).map_or("the worker", |a| a.role.as_str());
    serde_json::json!({
        "task": task,
        "agent": agent,
        "pending": place,
        "note": format!(
            "The task is Pending with {agent} ({role}), number {place} of its Pending tasks \
             ({slots}). x100 starts it on the task when it has room, urgent first, then normal, \
             then later, and the one assigned first within each; it calls `start`. Wait on its \
             report as for any task; cancel it with `cancel_task` if it is no longer needed."
        ),
    })
    .to_string()
}

pub(super) fn review(at: &At, task: TaskId, verdict: &Verdict) -> Result<Plan, Refusal> {
    let me = at.id();
    let rec = at
        .state
        .task(task)
        .filter(|_| at.observes_task(task))
        .ok_or_else(|| unseen_task(task))?;
    let assignment = match &rec.state {
        TaskState::InReview(a, _, ReviewState::Requested) => a.clone(),
        other => return early_review(at, task, other),
    };
    if assignment.delegator != Party::Agent(me) {
        return Err(format!(
            "you did not delegate task {task}: only its delegator reviews it ({}). Anyone above \
             it in the tree can `wait` on it, read it and `comment` on it",
            who(at.state, assignment.reviewer())
        ));
    }
    let mut events = vec![task_event(
        Actor::Agent(me),
        task,
        TaskEvent::Reviewed(verdict.clone()),
    )];
    match verdict {
        Verdict::Accept => Ok(Plan {
            commit: Vec::new(),
            events,
            merge: Some(MergePlan {
                task,
                by: me,
                from: assignment.assignee,
                builders: false,
            }),
            ..Plan::default()
        }),
        Verdict::SendBack { effort, .. } => {
            if let Some(wanted) = effort {
                let range = at
                    .project
                    .team
                    .effort(assignment.assignee)
                    .ok_or("the assignee has no effort range")?;
                let effort = range.clamp(*wanted);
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
            Ok(Plan {
                commit: Vec::new(),
                events,
                ..Plan::default()
            })
        }
        Verdict::Discard { .. } => {
            if let Some(from) = &assignment.handed_from {
                events.push(deliver(
                    at.ctx.clock,
                    from.assignee,
                    InboxItem::Task { task },
                ));
            }
            for b in at
                .state
                .task_branches(task)
                .filter(|b| b.worker == assignment.assignee)
            {
                events.push((
                    Actor::Daemon,
                    ProjectEvent::BranchUpdated {
                        branch: b.id,
                        head: b.head.clone(),
                        status: Some(x100_core::codebase::BranchStatus::Discarded),
                    },
                ));
            }
            Ok(Plan {
                commit: Vec::new(),
                events,
                ..Plan::default()
            })
        }
    }
}

fn unseen_task(task: TaskId) -> Refusal {
    format!(
        "there is no task {task} that you may see: you review tasks you delegated, and watch \
         the tasks you hold or that are below them"
    )
}

fn early_review(at: &At, task: TaskId, state: &TaskState) -> Result<Plan, Refusal> {
    let me = at.id();
    let assignment = state.assignment();
    let reviewer = assignment.map(|a| a.delegator);
    let is_reviewer = reviewer == Some(Party::Agent(me));
    if !at.observes_task(task) {
        return Err(unseen_task(task));
    }
    let by = |a: &Assignment| who(at.state, Party::Agent(a.assignee));
    let next = match state {
        TaskState::InReview(a, _, ReviewState::ChangesRequested(_)) => format!(
            "It is In review with changes requested: it is {}'s turn, and its next report goes to {}.",
            by(a),
            who(at.state, a.reviewer())
        ),
        TaskState::InReview(_, _, ReviewState::Approved) => {
            "It is approved and x100 is merging it: there is nothing left to review.".into()
        }
        TaskState::Done(..) => "It is Done: its report was accepted and its work landed.".into(),
        TaskState::PersonDone { .. } => {
            "It is Done: a person closed it, so there is no report to review.".into()
        }
        TaskState::Cancelled(..) => "It was cancelled: there is nothing to review.".into(),
        TaskState::Open => "Nobody holds it yet, so there is no report.".into(),
        TaskState::Pending(a) | TaskState::InProgress(a) => format!(
            "It is {} with {}: there is no report yet, and its report goes to {}.",
            state.name(),
            by(a),
            who(at.state, a.reviewer())
        ),
        TaskState::InReview(..) => String::new(),
    };
    let promise = match (is_reviewer, state) {
        (true, TaskState::Pending(_) | TaskState::InProgress(_)) => {
            " It will reach your inbox when it comes: `wait` for it, then `review`."
        }
        (true, TaskState::InReview(_, _, ReviewState::ChangesRequested(_))) => {
            " The next report will reach your inbox when it comes."
        }
        (false, _) => {
            " You are not its reviewer: you can `wait` on it, read it and `comment` on it."
        }
        _ => "",
    };
    Ok(Plan {
        reply: Some(
            serde_json::json!({
                "task": task,
                "reviewed": false,
                "state": state.name(),
                "note": format!("{next}{promise} Nothing was recorded."),
            })
            .to_string(),
        ),
        ..Plan::default()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Report,
    Comment,
}

#[derive(Clone, PartialEq, Eq)]
struct Said {
    op: Op,
    outcome: AgentOutcome,
    summary: String,
    coverage: Vec<Covered>,
    no_evidence: Option<String>,
    evidence: Vec<EvidenceDraft>,
}

impl Said {
    fn new(
        op: Op,
        outcome: &AgentOutcome,
        summary: &str,
        coverage: &[Covered],
        no_evidence: Option<&str>,
        evidence: &[EvidenceDraft],
    ) -> Said {
        Said {
            op,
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
                task: t,
                outcome,
                summary,
                no_evidence,
                evidence,
                coverage,
            } if *t == task => Some(Said::new(
                Op::Report,
                outcome,
                summary,
                coverage,
                no_evidence.as_deref(),
                evidence,
            )),
            ToolCall::Comment {
                on: CommentTarget::Task(t),
                body,
                evidence,
                request_review: true,
                no_evidence,
                ..
            } if *t == task => Some(Said::new(
                Op::Comment,
                &AgentOutcome::Completed,
                body,
                &[],
                no_evidence.as_deref(),
                evidence,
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
        "task {task} is {state} with a report that differs from this one in its operation, \
         outcome, summary, coverage, evidence or reason for none: the report you made stands for \
         this round and nothing was changed. To add to it, `comment` on the task thread (your \
         delegator is told), or wait for a review; if it is sent back, report again then"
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

pub(super) fn report(
    at: &At,
    task: TaskId,
    outcome: &AgentOutcome,
    summary: &str,
    no_evidence: Option<&str>,
    evidence: &[EvidenceDraft],
    coverage: &[Covered],
) -> Result<Plan, Refusal> {
    let said = Said::new(
        Op::Report,
        outcome,
        summary,
        coverage,
        no_evidence,
        evidence,
    );
    if let Some(done) = already_reported(at, task, said) {
        return done;
    }
    let mut pre_events = Vec::new();
    let extra_files = recording_files(evidence);
    if !evidence.is_empty() {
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
        let (_, _, events) = crate::comments::post_with_options(
            at.state,
            at.ctx.clock,
            Party::Agent(at.id()),
            CommentTarget::Task(task),
            comment_body,
            None,
            None,
            &[],
            evidence,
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

#[allow(clippy::too_many_arguments)]
pub(super) fn comment_and_request_review(
    at: &At,
    on: &CommentTarget,
    body: &str,
    in_reply_to: Option<x100_core::id::CommentId>,
    mentions: &[AgentId],
    evidence: &[EvidenceDraft],
    no_evidence: Option<&str>,
) -> Result<Plan, Refusal> {
    let CommentTarget::Task(task) = on else {
        return Err("`request_review` is only valid when commenting on a task (`tsk_...`)".into());
    };
    let said = Said::new(
        Op::Comment,
        &AgentOutcome::Completed,
        body,
        &[],
        no_evidence,
        evidence,
    );
    if let Some(done) = already_reported(at, *task, said) {
        return done;
    }
    let delegator = match at.held_task(*task) {
        Ok(a) => a.delegator,
        Err(refusal) => match failed_builder_task(at, *task) {
            Some(a) => a.delegator,
            None => return Err(refusal),
        },
    };
    let exclude = match delegator {
        Party::Agent(d) => Some(d),
        Party::Builder => None,
    };
    let (_, _, comment_events) = crate::comments::post_with_options(
        at.state,
        at.ctx.clock,
        Party::Agent(at.id()),
        CommentTarget::Task(*task),
        body,
        in_reply_to,
        None,
        mentions,
        evidence,
        false,
        exclude,
    )?;
    let extra_files = recording_files(evidence);
    report_with_prefix(
        at,
        *task,
        &AgentOutcome::Completed,
        body.trim(),
        no_evidence,
        &extra_files,
        &[],
        comment_events,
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
        super::coverage::check(at.state, task, coverage)?;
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
        Party::Agent(d) => events.push(deliver(at.ctx.clock, d, InboxItem::Report { task })),
        Party::Builder if completed => {
            events.push(task_event(
                Actor::Daemon,
                task,
                TaskEvent::Reviewed(Verdict::Accept),
            ));
            merge = Some(MergePlan {
                task,
                by: me,
                from: me,
                builders: true,
            });
        }
        Party::Builder => {}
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
    let stage = state.merge_of(t).map(|v| v.stage());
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
        Some(r) => format!("{a} ({})", r.role),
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
                    "- {name}, Pending with {} until it starts it: its report reaches your \
                     inbox, so `wait` for it, or cancel it with `cancel_task`",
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

fn delegated_parent(at: &At, parent: Option<TaskId>) -> Result<TaskId, Refusal> {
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
    if let Some(t) = at.driver_task()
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
        .collect();
    match work.as_slice() {
        [one] => Ok(*one),
        [] if work.len() < at.me.open_tasks.len() => Err(REFLECTION_DELEGATES_NOTHING.into()),
        [] if at.is_ceo() => Err(
            "You hold no task, and delegated work is always part of the \
             task it serves. Open the work first: `raise_task` at the top of the tree with \
             `serves`, the part of a spec it is for, then take it up with `start_task`, then \
             delegate its parts under it."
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
     `propose_change`. Work on the product goes under the task it serves: `raise_task` at the \
     top of the tree with `serves`, then take it up with `start_task`.";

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
    spec_links: &[SpecPart],
    spec_ids: &[x100_core::tool::SpecRef],
    codebases: &[x100_core::id::CodebaseId],
    size: Option<Size>,
) -> Result<Plan, Refusal> {
    if title.trim().is_empty() {
        return Err("a task needs a title".into());
    }
    at.files_exist(attachments)?;
    let mut named_ids = crate::tree::resolve_spec_refs(at.state, spec_ids)?;
    for cid in codebases {
        if at.state.codebase(*cid).is_none() {
            return Err(format!("there is no codebase {cid}"));
        }
    }
    let linked = crate::tree::link_specs(at.state, spec_links)?;
    for id in &linked.ids {
        if !named_ids.contains(id) {
            named_ids.push(*id);
        }
    }
    let spec_ids = &named_ids;
    let (parent, links) = crate::tree::raised(
        at.state,
        at.id(),
        parent,
        &linked.parts,
        spec_ids,
        !linked.unresolved.is_empty(),
    )?;
    let (serves, also_serves) = Task::split_links(links);
    let ask = if linked.unresolved.is_empty() {
        ask.to_owned()
    } else {
        let list: Vec<String> = linked
            .unresolved
            .iter()
            .map(|(r, offered)| format!("\"{r}\": {offered}"))
            .collect();
        format!(
            "{ask}\n\nSpec reference to correct, matched no line item or specification, so \
             the task is not linked to it yet. Link it with `update_task` `spec_links` or \
             `spec_ids`. {}",
            list.join(" ")
        )
    };
    let task = Task {
        id: new_id(at.ctx.clock, TaskId::new),
        title: title.to_owned(),
        ask,
        part: part.clone(),
        raised_by: Party::Agent(at.id()),
        attachments: attachments.to_vec(),
        parent,
        serves,
        also_serves,
        spec_ids: spec_ids.to_vec(),
        codebases: codebases.to_vec(),
    };
    let id = task.id;
    let unresolved = linked.unresolved.clone();
    let mut events = vec![(
        Actor::Agent(at.id()),
        ProjectEvent::TaskOpened {
            task,
            opening: Opening::Raised,
        },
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
    let reply = (!unresolved.is_empty()).then(|| {
        serde_json::json!({
            "task": id,
            "unresolved": unresolved.iter().map(|(r, _)| r).collect::<Vec<_>>(),
            "offered": unresolved.iter().map(|(_, o)| o).collect::<Vec<_>>(),
            "note": "The task is raised with those spec references left unlinked and noted in \
                     its ask. Link it with `update_task` when you know the item; a task at the \
                     top of the tree needs a link before the project lead takes it up.",
        })
        .to_string()
    });
    Ok(Plan {
        events,
        reply,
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

pub(super) fn start(at: &At, task: TaskId) -> Result<Plan, Refusal> {
    if at.state.task(task).is_some_and(|r| r.assigned_to_builder) {
        return Err("this task is assigned to the builder".into());
    }
    if let Some(a) = failed_builder_task(at, task) {
        return Ok(Plan {
            events: vec![task_event(
                Actor::Agent(a.assignee),
                task,
                TaskEvent::Reviewed(Verdict::SendBack {
                    note: "Resumed by the project lead.".into(),
                    effort: None,
                }),
            )],
            ..Plan::default()
        });
    }
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    if matches!(rec.state, TaskState::Open)
        && rec.task.parent.is_none()
        && rec.task.raised_by != Party::Builder
        && rec.spec_links().is_empty()
        && rec.spec_ids().is_empty()
        && at.state.reflection_of(task).is_none()
    {
        return Err(format!(
            "task {task} is at the top of the tree and not linked to a spec yet, which its \
             raise left to correct (see its ask). Link it with `update_task` `spec_links` or \
             `spec_ids`, then take it up"
        ));
    }
    match &rec.state {
        TaskState::Pending(a) if a.assignee == at.id() => {
            return Ok(Plan {
                events: vec![task_event(Actor::Agent(at.id()), task, TaskEvent::Started)],
                ..Plan::default()
            });
        }
        TaskState::Pending(a) => {
            return Err(format!(
                "task {task} is Pending with {}: only its assignee starts it",
                who(at.state, Party::Agent(a.assignee))
            ));
        }
        TaskState::Open if at.is_ceo() => {}
        TaskState::Open => {
            return Err(format!(
                "task {task} is Open: nobody is assigned, and only the project lead takes up the \
                 builder's work. Its manager assigns it with `delegate`"
            ));
        }
        other => {
            return Err(format!(
                "task {task} is {}: only a Pending task assigned to you, or for the project lead a \
                 planned task nobody holds or a failed builder task in review, is started",
                other.name()
            ));
        }
    }
    let live_above = at
        .state
        .ancestry(task)
        .into_iter()
        .skip(1)
        .find(|t| at.state.task(*t).is_some_and(|r| !r.state.is_finished()));
    if let Some(above) = live_above {
        return Err(format!(
            "task {task} is part of {above}, which is not finished: work under live work is \
             handed out by whoever holds it. If that is you, `delegate` it to a lead."
        ));
    }
    let me = at.id();
    let assignment = Assignment {
        delegator: Party::Builder,
        assignee: me,
        effort: crate::builder::builder_effort(at.state, me),
        models: vec![],
        parent_tier: None,
        parent_run: None,
        handed_from: None,
        fresh: false,
    };
    Ok(Plan {
        events: vec![task_event(
            Actor::Agent(me),
            task,
            TaskEvent::Delegated(assignment),
        )],
        ..Plan::default()
    })
}

fn late_note(
    at: &At,
    task: TaskId,
    progress: &Progress,
    effort: Option<Effort>,
    relinks: bool,
) -> Option<Result<Plan, Refusal>> {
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
        crate::comments::post(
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
    progress: &Progress,
    effort: Option<Effort>,
    spec_links: Option<&[SpecPart]>,
    spec_ids: Option<&[x100_core::tool::SpecRef]>,
) -> Result<Plan, Refusal> {
    let relinks = (spec_links.is_some() || spec_ids.is_some()) && effort.is_none();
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
                            && (r.task.raised_by == Party::Agent(at.id()) || at.is_ceo())
                    }) =>
                {
                    (None, false)
                }
                _ => return late_note(at, task, progress, effort, relinks).unwrap_or(Err(refusal)),
            }
        }
    };
    let mut events = Vec::new();
    if holder {
        events.push(task_event(
            Actor::Agent(at.id()),
            task,
            TaskEvent::ProgressNoted(progress.clone()),
        ));
    }
    if let Some(wanted) = effort {
        let range = at
            .project
            .team
            .effort(at.id())
            .ok_or("you have no effort range")?;
        let effort = range.clamp(wanted);
        if assignment.as_ref().is_some_and(|a| effort != a.effort) {
            events.push(task_event(
                Actor::Daemon,
                task,
                TaskEvent::EffortChanged(effort),
            ));
        }
    }
    if let Some(raw_links) = spec_links {
        let links = crate::tree::spec_parts(at.state, raw_links)?;
        let rec = at
            .state
            .task(task)
            .ok_or_else(|| format!("there is no task {task}"))?;
        let is_top_product_epic = rec.task.parent.is_none()
            && at.state.reflection_of(task).is_none()
            && !rec.spec_links().is_empty();
        if is_top_product_epic && links.is_empty() {
            return Err(
                "a task at the top of the tree stays linked to at least one spec section or line \
                 item: pass at least one entry in `spec_links`"
                    .into(),
            );
        }
        if links != rec.spec_links() {
            events.push(task_event(
                Actor::Agent(at.id()),
                task,
                TaskEvent::SpecLinksSet(links),
            ));
        }
    }
    if let Some(named) = spec_ids {
        let sids = crate::tree::resolve_spec_refs(at.state, named)?;
        events.push(task_event(
            Actor::Agent(at.id()),
            task,
            TaskEvent::SpecIdsSet(sids),
        ));
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

pub(crate) fn merged(
    state: &ProjectState,
    clock: &dyn Clock,
    plan: &MergePlan,
    merge: ActionId,
    outcome: Result<x100_core::git::CommitId, (ChangesBy, String)>,
) -> Events {
    let (by, conflict) = match outcome {
        Ok(commit) => {
            let mut events = vec![
                task_event(
                    Actor::Daemon,
                    plan.task,
                    TaskEvent::Merged {
                        commit: commit.clone(),
                    },
                ),
                gate::finished(merge, None),
            ];
            for b in state
                .task_branches(plan.task)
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
            if let Some((parent, holder)) = last_child_in(state, plan.task)
                && holder != plan.by
            {
                events.push(deliver(clock, holder, InboxItem::Task { task: parent }));
            }
            if plan.builders {
                let round_ended = crate::rounds::ended_by_report(state, plan.task);
                let accepted = round_ended.is_empty();
                events.extend(round_ended);
                if accepted {
                    let task = plan.task;
                    let reflection = crate::reflect::started(state, clock, &events, |_| {
                        Some(x100_core::signal::Trigger::Accepted { task })
                    });
                    events.extend(reflection);
                }
            }
            return events;
        }
        Err(error) => error,
    };
    let assignee = state
        .task(plan.task)
        .and_then(|t| t.state.assignment())
        .map_or(plan.from, |a| a.assignee);
    vec![
        task_event(
            Actor::Daemon,
            plan.task,
            TaskEvent::MergeFailed {
                conflict: conflict.clone(),
                by,
            },
        ),
        gate::finished(merge, Some(conflict)),
        deliver(clock, assignee, InboxItem::Task { task: plan.task }),
    ]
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

pub(crate) fn promoted(state: &ProjectState, clock: &dyn Clock) -> Events {
    state
        .promotions()
        .into_iter()
        .flat_map(|(task, agent)| {
            [
                task_event(Actor::Daemon, task, TaskEvent::Scheduled),
                deliver(clock, agent, InboxItem::Task { task }),
            ]
        })
        .collect()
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
    } else if let Party::Agent(d) = a.delegator {
        events.push(deliver(clock, d, InboxItem::Report { task }));
    }
    events
}
