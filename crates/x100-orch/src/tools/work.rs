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
    name: Option<&str>,
    reuse: Option<RunId>,
    task: &Delegated,
    effort: Effort,
    priority: Priority,
    size: Option<Size>,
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
            events.extend(started_by(at, parent));
            let id = new_id(at.ctx.clock, TaskId::new);
            let task = Task {
                id,
                title: title.clone(),
                ask: ask.clone(),
                part: None,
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
                None if at.is_lead() && raised.builder_request_id.is_some() => {}
                None if at.is_lead() => {
                    return Err(format!(
                        "task {id} is at the top of the tree, which is the builder's work: take \
                         it up yourself with `start_task`, then delegate its parts"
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

fn started_by(at: &At, task: TaskId) -> Option<(Actor, ProjectEvent)> {
    let rec = at.state.task(task)?;
    matches!(&rec.state, TaskState::Pending(a) if a.assignee == at.id())
        .then(|| task_event(Actor::Agent(at.id()), task, TaskEvent::Started))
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
            "The task is Pending with {with} on run {run}{words}. x100 starts it when there is \
             room; it calls `start`. Wait on its report as for any task; cancel it with \
             `cancel_task` if it is no longer needed."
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
             it in the tree can `wait` on it, read it and `post` on it",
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
        (false, _) => " You are not its reviewer: you can `wait` on it, read it and `post` on it.",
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

#[derive(Clone, PartialEq, Eq)]
struct Said {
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
    ) -> Said {
        Said {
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
                outcome,
                summary,
                coverage,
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
        "task {task} is {state} with a report that differs from this one in its outcome, summary, \
         coverage, evidence or reason for none: the report you made stands for this round and \
         nothing was changed. To add to it, `post` on the task thread (your delegator is told), \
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
        true => "To tell the builder, `post` with `to: \"lead\"`",
        false => "To tell your delegator anything more, `post` on its thread",
    };
    Some(format!("task {task} is {done}. {tell}."))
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
    let said = Said::new(outcome, summary, coverage, no_evidence, evidence);
    if let Some(done) = already_reported(at, task, said) {
        return done;
    }
    if let Some(done) = done_refusal(at, task) {
        return Err(done);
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
        .collect();
    match work.as_slice() {
        [one] => Ok(*one),
        [] if work.len() < at.me.open_tasks.len() => Err(REFLECTION_DELEGATES_NOTHING.into()),
        [] if at.is_lead() => Err(
            "You hold no task, and delegated work is always part of the \
             task it serves. Open the work first: `raise_task` at the top of the tree, linked \
             with `specs` to the spec headings it is for, then take it up with `start_task`, \
             then delegate its parts under it."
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
     `propose_change`. Work on the product goes under the task it belongs to: `raise_task` at the \
     top of the tree, then take it up with `start_task`.";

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
        raised_by: Party::Agent(at.id()),
        attachments: attachments.to_vec(),
        parent,
        specs: specs.to_vec(),
        codebases: codebases.to_vec(),
    };
    let id = task.id;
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
        TaskState::Open if at.is_lead() => {}
        TaskState::Open => {
            return Err(format!(
                "task {task} is Open: nobody is assigned, and only the project lead takes up the \
                 builder's work. Whoever holds the task above it hands it out with `delegate`"
            ));
        }
        other if other.worked_by() == Some(at.id()) => {
            return Ok(Plan {
                reply: Some(
                    serde_json::json!({
                        "task": task,
                        "state": other.name(),
                        "already": "started",
                        "note": format!(
                            "Task {task} is already {} and yours: nothing changed. Carry on \
                             with its work.",
                            other.name()
                        ),
                    })
                    .to_string(),
                ),
                ..Plan::default()
            });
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
             handed out by whoever holds it. If that is you, `delegate` it."
        ));
    }
    let me = at.id();
    let assignment = Assignment {
        reuse: None,
        delegator: Party::Builder,
        assignee: me,
        effort: crate::builder::builder_effort(at.state),
        models: vec![],
        parent_tier: None,
        parent_run: None,
        handed_from: None,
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
                         thread as a post, and nothing about the task changed.",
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
            "nothing to update: set `progress` (with `done`), `effort` or `specs`, or use `post` \
             for a text note on the task"
                .into(),
        );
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
        return crate::comments::post_with_options(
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
                let task = plan.task;
                let reflection = crate::reflect::started(state, clock, &events, |_| {
                    Some(x100_core::signal::Trigger::Accepted { task })
                });
                events.extend(reflection);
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
