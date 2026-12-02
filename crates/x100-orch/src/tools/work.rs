//! Tasks: `delegate`, `review`, `report`, `raise_task` and `update_task`, and what a merge's
//! outcome does to an accepted task.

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
    Assignment, Opening, Outcome, Progress, Report, Task, TaskEvent, TaskFailure, TaskState,
    Verdict,
};
use x100_core::time::Clock;
use x100_core::tool::{AgentOutcome, Delegated, Delegatee};

use super::{At, MergePlan, Plan, Refusal, who};
use crate::branches::{Target, own_changes_words};
use crate::ctx::Events;
use crate::gate;
use crate::ids::new_id;
use crate::settle::deliver;

fn task_event(by: Actor, task: TaskId, event: TaskEvent) -> (Actor, ProjectEvent) {
    (by, ProjectEvent::Task { task, event })
}

pub(super) fn delegate(
    at: &At,
    to: &Delegatee,
    task: &Delegated,
    effort: Effort,
    priority: Priority,
    size: Option<Size>,
    models: &[ModelChoice],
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
            if !at.project.is_initialized() {
                return Err(super::setup::uninitialized(at));
            }
            if role.trim().is_empty() {
                return Err("a new worker needs a role".into());
            }
            if own.is_some() && !at.is_ceo() {
                return Err(
                    "leave `effort` out. The chief sets a worker's range with `set_effort`".into(),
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
    // A worker given more than it may run at once would only put it off: it waits in a queue.
    let queues = at.state.delegation_queues(assignee);
    let given = |a: Assignment| {
        if queues {
            TaskEvent::Queued(a)
        } else {
            TaskEvent::Delegated(a)
        }
    };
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
                    opening: if queues {
                        Opening::Queued(assignment)
                    } else {
                        Opening::Delegated(assignment)
                    },
                },
            ));
            id
        }
        Delegated::Raised(id) => {
            let raised = at
                .state
                .task(*id)
                .ok_or_else(|| format!("there is no task {id}"))?;
            if !matches!(raised.state, TaskState::NewIdea) {
                return Err(format!(
                    "task {id} is {}: only a raised task that nobody holds can be delegated",
                    raised.state.name()
                ));
            }
            match raised.task.parent {
                None if at.is_ceo() => {
                    return Err(format!(
                        "task {id} is at the top of the tree, which is the builder's work: take \
                         it up yourself with `start_task`, then delegate its parts to your leads"
                    ));
                }
                Some(p) if at.state.holds_branch(me, p) => {}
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
    // The delegator estimates what it hands out. A task handed on already has the estimate of
    // whoever gave it, which only that delegator or the builder changes; naming the size it has
    // already changes nothing, so it is accepted and nothing is recorded.
    let had = match task {
        Delegated::Held(held) => at.state.task(*held).and_then(|t| t.size),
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
    if queues {
        let priority = match at.state.task(id) {
            Some(t) if priority.is_normal() => t.priority,
            _ => priority,
        };
        return Ok(Plan {
            commit: vec![me],
            events,
            reply: Some(queued_reply(at.state, id, assignee, priority)),
            ..Plan::default()
        });
    }
    events.push(deliver(
        at.ctx.clock,
        assignee,
        InboxItem::Task { task: id },
    ));
    Ok(Plan {
        commit: vec![me],
        events,
        ..Plan::default()
    })
}

/// What a delegator is told of a task that went into its worker's queue: its place in the queue,
/// counting the tasks of its priority or above already there, and how the worker's slots stand.
fn queued_reply(state: &ProjectState, task: TaskId, agent: AgentId, priority: Priority) -> String {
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
        "queued": place,
        "note": format!(
            "{agent} ({role}) has no slot free for it ({slots}), so this task waits in its \
             queue, number {place}, and nothing is sent to it yet. It starts when a slot \
             frees, urgent first, then normal, then later, and the one queued first within \
             each. Wait on its report as for any task; discard it with `discard_task` if it is \
             no longer needed."
        ),
    })
    .to_string()
}

pub(super) fn review(at: &At, task: TaskId, verdict: &Verdict) -> Result<Plan, Refusal> {
    let me = at.id();
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    let assignment = match &rec.state {
        TaskState::InReview(a, _) => a.clone(),
        other => {
            return Err(format!(
                "task {task} is {}: only a reported task is reviewed",
                other.name()
            ));
        }
    };
    if assignment.delegator != Party::Agent(me) {
        return Err(format!(
            "you did not delegate task {task}: only its delegator reviews it"
        ));
    }
    let mut events = vec![task_event(
        Actor::Agent(me),
        task,
        TaskEvent::Reviewed(verdict.clone()),
    )];
    match verdict {
        Verdict::Accept if !at.ctx.own_changes.is_empty() => {
            Err(own_changes_words(me, at.ctx.own_changes))
        }
        Verdict::Accept => Ok(Plan {
            commit: Vec::new(),
            events,
            merge: Some(MergePlan {
                task,
                by: me,
                from: assignment.assignee,
                into: Target::accepting(at.state, me, task),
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
            // Only the assignee's: a task handed on has its holder's branch too, which goes on.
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

/// A top-level builder task that failed into `InReview` while assigned to the caller. The builder
/// has no `review` tool, so the chief needs to be able to resume or re-report it without getting
/// deadlocked in `InReview`.
pub(super) fn failed_builder_task(at: &At, task: TaskId) -> Option<Assignment> {
    let rec = at.state.task(task)?;
    if at.state.reflection_of(task).is_some() {
        return None;
    }
    match &rec.state {
        TaskState::InReview(a, r)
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
) -> Result<Plan, Refusal> {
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
        pre_events,
    )
}

/// Posts a comment (with optional evidence) and atomically requests a review (reporting `task`
/// completed) so the delegator receives a single `InboxItem::Report` notification with the
/// comment and evidence already attached.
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

fn report_with_prefix(
    at: &At,
    task: TaskId,
    outcome: &AgentOutcome,
    summary: &str,
    no_evidence: Option<&str>,
    extra_recordings: &[FileId],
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
    if !at.ctx.own_changes.is_empty() {
        return Err(own_changes_words(me, at.ctx.own_changes));
    }
    let outcome = match outcome {
        AgentOutcome::Completed => Outcome::Completed,
        AgentOutcome::Failed { reason } => Outcome::Failed(TaskFailure::Assignee {
            reason: reason.clone(),
        }),
    };
    let completed = outcome == Outcome::Completed;
    // Its report carries its branch up, which must hold the work it accepted.
    if completed && let Some(t) = at.state.merging_into(me) {
        return Err(merging_words(at.state, t));
    }
    // Nor may it go up while work delegated under the task is still out: the task would be done
    // without it. A failed report always goes, so an agent can give up.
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
    let report = Report {
        outcome,
        summary: summary.to_owned(),
        shown,
    };
    if resumed {
        events.push(task_event(
            Actor::Agent(me),
            task,
            TaskEvent::Reviewed(Verdict::SendBack {
                note: "Resumed by the chief for a new report.".into(),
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
        // A reflection changed no code, so its report ends it with nothing to merge, completed
        // or not, and the next reflection may start.
        _ if at.state.reflection_of(task).is_some() => {
            events.push(task_event(Actor::Daemon, task, TaskEvent::Closed));
        }
        Party::Agent(d) => events.push(deliver(at.ctx.clock, d, InboxItem::Report { task })),
        // The builder has no review step: a completed task is accepted as it is reported, and
        // the CEO's branch merged into main. A failed one stays in review, shown in the chat.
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
                into: Target::Main,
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

/// Why a report waits for the merge of task `t` into the reporter's branch, and what to do: wait
/// on the merge, which ends when it lands or goes back, so the turn that waits is not one without
/// progress and the report carries the work up.
fn merging_words(state: &ProjectState, t: TaskId) -> String {
    let title = state
        .task(t)
        .map_or(String::new(), |r| r.task.title.clone());
    let stage = state.merge_of(t).map(|v| v.stage());
    let why = match stage {
        Some(MergeStage::Held) => "its merge waits for the builder's review",
        Some(MergeStage::Checking) => "the project's check command runs on its merge first",
        Some(MergeStage::CheckStuck) => {
            "its check could not run, and the builder decides whether to run it again"
        }
        _ => "its merge is still being made",
    };
    format!(
        "the work of task {t} ({title}), which you accepted, is not in your branch yet: {why}. \
         Your report would go up without it. `wait` until your inbox says it has landed, \
         then report; if it goes back to its assignee instead, you are told why, and you review \
         its next report as before."
    )
}

/// The tasks under `task` that were delegated and are not finished: queued, in progress, or
/// reported and waiting for review. A task only planned, never delegated, holds no work, and a
/// discarded one is done with, so neither keeps the task open. Below an open task, its assignee
/// answers for the rest, so the walk stops there.
fn open_below(state: &ProjectState, task: TaskId) -> Vec<TaskId> {
    let mut open = Vec::new();
    let mut next: Vec<TaskId> = state
        .task(task)
        .map_or_else(Vec::new, |r| r.children.clone());
    next.reverse();
    while let Some(t) = next.pop() {
        let Some(rec) = state.task(t) else { continue };
        match rec.state {
            TaskState::Queued(_) | TaskState::InProgress(_) | TaskState::InReview(..) => {
                open.push(t)
            }
            _ => next.extend(rec.children.iter().rev().copied()),
        }
    }
    open
}

/// Why a completed report of `task` is refused while `open` is still out under it, naming each
/// open task by number, id and assignee, and what to do about each.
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
                TaskState::InReview(a, _) if a.delegator == Party::Agent(me) => format!(
                    "- {name}, reported by {}: review it with `review`",
                    who(a.assignee)
                ),
                TaskState::InReview(a, _) => format!(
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
                TaskState::Queued(a) => format!(
                    "- {name}, queued for {} until a slot of its frees: its report reaches \
                     your inbox, so `wait` for it, or discard it with `discard_task`",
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

/// Whether the caller may hand `task` on whole: it holds the task and has not broken it down.
/// A task with parts is handed out part by part, so each part's report comes back to it.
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

/// Where a task the caller delegates goes: under `parent`, which must be in a branch it holds,
/// or under the one task it holds. Delegated work is always part of the delegator's own.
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
    // A driver on one of its tasks delegates a part of that task, which is where its work is.
    if let Some(t) = at.driver_task()
        && at.me.open_tasks.contains(&t)
        && at.state.reflection_of(t).is_none()
    {
        return Ok(t);
    }
    // A reflection changes notes and skills and merges nothing, so no work goes under it.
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

/// The tasks the caller holds, for a refusal that asks it to name one.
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
    let spec_ids = &crate::tree::resolve_spec_refs(at.state, spec_ids)?;
    for cid in codebases {
        if at.state.codebase(*cid).is_none() {
            return Err(format!("there is no codebase {cid}"));
        }
    }
    let (parent, links) = crate::tree::raised(at.state, at.id(), parent, spec_links, spec_ids)?;
    let (serves, also_serves) = Task::split_links(links);
    let task = Task {
        id: new_id(at.ctx.clock, TaskId::new),
        title: title.to_owned(),
        ask: ask.to_owned(),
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
    // Whoever would hand it out hears of it, so a bug a worker finds is not lost.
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

/// Change a task's size, for its delegator, with the reason the timeline shows.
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

/// The chief takes up planned work as the builder's: a task at the top of the tree, a follow-up
/// under work that is finished, or a failed builder task left in `InReview`. Anything under live
/// work is a lead's to be given.
pub(super) fn start(at: &At, task: TaskId) -> Result<Plan, Refusal> {
    if let Some(a) = failed_builder_task(at, task) {
        return Ok(Plan {
            events: vec![task_event(
                Actor::Agent(a.assignee),
                task,
                TaskEvent::Reviewed(Verdict::SendBack {
                    note: "Resumed by the chief.".into(),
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
    if !matches!(rec.state, TaskState::NewIdea) {
        return Err(format!(
            "task {task} is {}: only a planned task nobody holds, or a failed builder task in \
             review, can be started",
            rec.state.name()
        ));
    }
    let live_above = at.state.ancestry(task).into_iter().skip(1).find(|t| {
        at.state
            .task(*t)
            .is_some_and(|r| !matches!(r.state, TaskState::Done(..)))
    });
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

pub(super) fn update(
    at: &At,
    task: TaskId,
    progress: &Progress,
    effort: Option<Effort>,
    spec_links: Option<&[SpecPart]>,
    spec_ids: Option<&[x100_core::tool::SpecRef]>,
) -> Result<Plan, Refusal> {
    // The agent holding the task notes its progress and may change its effort. A manager that
    // handed the task on whole, and gets it back once the work below is accepted, may relink it
    // alone: its progress note would overwrite the holder's, so none is recorded.
    let (assignment, holder) = match at.held_task(task) {
        Ok(assignment) => (assignment, true),
        Err(refusal) => {
            let handed_on = at
                .state
                .task(task)
                .and_then(|rec| rec.state.assignment())
                .filter(|a| a.handed_on_by(at.id()));
            match handed_on {
                Some(a) if (spec_links.is_some() || spec_ids.is_some()) && effort.is_none() => {
                    (a.clone(), false)
                }
                _ => return Err(refusal),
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
        if effort != assignment.effort {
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

/// What the merge of an accepted task did: the task is Done, with the commit its target now
/// points at, or back with the agent that handed it on, or back with its assignee with why it
/// failed. `merge` is the merge's action, whose
/// end is recorded with it.
pub(crate) fn merged(
    state: &ProjectState,
    clock: &dyn Clock,
    plan: &MergePlan,
    merge: ActionId,
    outcome: Result<x100_core::git::CommitId, String>,
) -> Events {
    let conflict = match outcome {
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
            // Only the branch merged: a task handed on has its holder's too, which goes on.
            for b in state
                .task_branches(plan.task)
                .filter(|b| b.worker == plan.from)
            {
                events.push((
                    Actor::Daemon,
                    ProjectEvent::BranchUpdated {
                        branch: b.id,
                        head: commit.clone(),
                        status: Some(x100_core::codebase::BranchStatus::Merged),
                    },
                ));
            }
            // A task handed on is back with the agent that handed it, to report it in turn.
            if let Some(from) = state
                .task(plan.task)
                .and_then(|t| t.state.assignment())
                .and_then(|a| a.handed_from.as_deref())
            {
                events.push(deliver(
                    clock,
                    from.assignee,
                    InboxItem::Task { task: plan.task },
                ));
            }
            if plan.into == Target::Main {
                let round_ended = crate::rounds::ended_by_report(state, plan.task);
                // A round's end is reflected on once its score is in, not twice.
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
            },
        ),
        gate::finished(merge, Some(conflict)),
        deliver(clock, assignee, InboxItem::Task { task: plan.task }),
    ]
}

/// The queued tasks whose workers have a slot free, each promoted and delivered to its worker in
/// one append, so a restart neither loses a delivery nor makes one twice.
pub(crate) fn promoted(state: &ProjectState, clock: &dyn Clock) -> Events {
    state
        .promotions()
        .into_iter()
        .flat_map(|(task, agent)| {
            [
                task_event(Actor::Daemon, task, TaskEvent::Promoted),
                deliver(clock, agent, InboxItem::Task { task }),
            ]
        })
        .collect()
}

/// The daemon reports a task failed on its assignee's behalf, so it ends in a report to its
/// delegator even when the assignee cannot make one.
pub(crate) fn report_failed(
    state: &ProjectState,
    clock: &dyn Clock,
    task: TaskId,
    failure: TaskFailure,
    summary: String,
) -> Events {
    let Some(TaskState::InProgress(a)) = state.task(task).map(|t| &t.state) else {
        return Vec::new();
    };
    let report = Report {
        outcome: Outcome::Failed(failure),
        summary,
        shown: Shown::Nothing,
    };
    let mut events = vec![task_event(Actor::Daemon, task, TaskEvent::Reported(report))];
    if state.reflection_of(task).is_some() {
        events.push(task_event(Actor::Daemon, task, TaskEvent::Closed));
    } else if let Party::Agent(d) = a.delegator {
        events.push(deliver(clock, d, InboxItem::Report { task }));
    }
    events
}
