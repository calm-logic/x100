//! Tasks: `delegate`, `review`, `report`, `raise_task` and `update_task`, and what a merge's
//! outcome does to an accepted task.

use x100_core::agent::{Agent, Position};
use x100_core::capacity::Priority;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::evidence::Shown;
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::id::{ActionId, AgentId, FileId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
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

fn is_lead(at: &At, agent: AgentId) -> bool {
    matches!(at.project.team.position(agent), Some(Position::Lead { .. }))
        && !at.project.team.is_retired(agent)
}

/// Why the chief's task for anyone but one of its leads is refused, and what to do instead. The
/// chief manages the work through leads it names for the project's areas, so the system, not
/// the prompt, keeps it from running workers itself.
fn through_a_lead(at: &At) -> Refusal {
    let team = &at.project.team;
    let ever_formed = team
        .members()
        .any(|(_, p)| matches!(p, Position::Lead { .. }));
    let leads: Vec<String> = team
        .members()
        .filter(|(id, _)| is_lead(at, *id))
        .map(|(id, _)| who(at.state, Party::Agent(id)))
        .collect();
    let head = "As the chief you hand work only to your leads, and each lead starts the workers \
                for its part.";
    if !ever_formed {
        format!(
            "{head} You have no lead yet: form one with `form_team`, named for the area of the \
             work, such as Tech for a web app or another technical project, Marketing, or Data \
             for a data analysis. One lead is enough for a small project. Then `delegate` this \
             task to that lead."
        )
    } else if leads.is_empty() {
        format!(
            "{head} No lead is left on the team: ask the builder for one with `propose_change` \
             (team, `add_lead`), named for the area of the work, then `delegate` this task to it."
        )
    } else {
        format!(
            "{head} `delegate` this task to the lead whose area it is: {}. For an area none of \
             them covers, ask the builder for another lead with `propose_change` (team, \
             `add_lead`).",
            leads.join(", ")
        )
    }
}

pub(super) fn delegate(
    at: &At,
    to: &Delegatee,
    task: &Delegated,
    effort: Effort,
    priority: Priority,
) -> Result<Plan, Refusal> {
    let me = at.id();
    let team = &at.project.team;
    if at.is_ceo() && !matches!(to, Delegatee::Child(a) if is_lead(at, *a)) {
        return Err(through_a_lead(at));
    }
    let mut events = Vec::new();
    let (assignee, range) = match to {
        Delegatee::Child(a) => {
            at.live_agent(*a)?;
            if *a == me {
                return Err("an agent does not delegate to itself".into());
            }
            if !at.is_my_child(*a) {
                return Err(format!(
                    "{} is not one of your agents: delegate to your own agents or start a new \
                     worker; leads ask each other for help by message",
                    who(at.state, Party::Agent(*a))
                ));
            }
            (*a, team.effort(*a).ok_or("the agent has no effort range")?)
        }
        Delegatee::NewWorker {
            role,
            charter,
            effort: own,
        } => {
            if role.trim().is_empty() {
                return Err("a new worker needs a role".into());
            }
            if own.is_some() {
                return Err(
                    "a new worker has your effort range: leave `effort` out. The chief changes \
                     a worker's range with `set_effort`"
                        .into(),
                );
            }
            let id = new_id(at.ctx.clock, AgentId::new);
            let agent = Agent {
                id,
                role: role.clone(),
                charter: charter.clone(),
                position: Position::Worker {
                    parent: me,
                    effort: None,
                },
                appearance: at.child_look(&[]),
            };
            events.push((Actor::Agent(me), ProjectEvent::AgentAdded(agent)));
            (id, team.effort(me).ok_or("you have no effort range")?)
        }
    };
    let assignment = Assignment {
        delegator: Party::Agent(me),
        assignee,
        effort: range.clamp(effort),
    };
    let id = match task {
        Delegated::New {
            title,
            ask,
            attachments,
            parent,
        } => {
            if title.trim().is_empty() {
                return Err("a task needs a title".into());
            }
            at.files_exist(attachments)?;
            let parent = delegated_parent(at, *parent)?;
            let id = new_id(at.ctx.clock, TaskId::new);
            let task = Task {
                id,
                title: title.clone(),
                ask: ask.clone(),
                part: None,
                raised_by: Party::Agent(me),
                attachments: attachments.clone(),
                parent: Some(parent),
                serves: None,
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
            events.push(task_event(
                Actor::Agent(me),
                *id,
                TaskEvent::Delegated(assignment),
            ));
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
                into: Target::Agent(me),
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
    }
}

pub(super) fn report(
    at: &At,
    task: TaskId,
    outcome: &AgentOutcome,
    summary: &str,
    no_evidence: Option<&str>,
) -> Result<Plan, Refusal> {
    let me = at.id();
    let assignment = at.held_task(task)?;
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
    let shown = super::evidence::shown(at, task, &outcome, at.ctx.pages, no_evidence)?;
    let report = Report {
        outcome,
        summary: summary.to_owned(),
        shown,
    };
    let mut events = vec![task_event(
        Actor::Agent(me),
        task,
        TaskEvent::Reported(report),
    )];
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
         Your report would go up without it. Wait on it with `wait` on `merge` = {t}, then \
         report once it has landed; if it goes back to its assignee instead, you are told why, \
         and you review its next report as before."
    )
}

/// Where a task the caller delegates goes: under `parent`, which must be in a branch it holds,
/// or under the one task it holds. Delegated work is always part of the delegator's own.
fn delegated_parent(at: &At, parent: Option<TaskId>) -> Result<TaskId, Refusal> {
    let me = at.id();
    if let Some(p) = parent {
        let rec = at
            .state
            .task(p)
            .ok_or_else(|| format!("there is no task {p} to put it under"))?;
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

pub(super) fn raise(
    at: &At,
    title: &str,
    ask: &str,
    part: &Option<String>,
    attachments: &[FileId],
    parent: Option<TaskId>,
    serves: Option<&SpecPart>,
) -> Result<Plan, Refusal> {
    if title.trim().is_empty() {
        return Err("a task needs a title".into());
    }
    at.files_exist(attachments)?;
    let (parent, serves) = crate::tree::raised(at.state, Party::Agent(at.id()), parent, serves)?;
    let task = Task {
        id: new_id(at.ctx.clock, TaskId::new),
        title: title.to_owned(),
        ask: ask.to_owned(),
        part: part.clone(),
        raised_by: Party::Agent(at.id()),
        attachments: attachments.to_vec(),
        parent,
        serves,
    };
    let id = task.id;
    let mut events = vec![(
        Actor::Agent(at.id()),
        ProjectEvent::TaskOpened {
            task,
            opening: Opening::Raised,
        },
    )];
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

/// The chief takes up planned work as the builder's: a task at the top of the tree, or a
/// follow-up under work that is finished. Anything under live work is a lead's to be given.
pub(super) fn start(at: &At, task: TaskId) -> Result<Plan, Refusal> {
    let rec = at
        .state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    if !matches!(rec.state, TaskState::NewIdea) {
        return Err(format!(
            "task {task} is {}: only a planned task nobody holds is taken up",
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
) -> Result<Plan, Refusal> {
    let assignment = at.held_task(task)?;
    let mut events = vec![task_event(
        Actor::Agent(at.id()),
        task,
        TaskEvent::ProgressNoted(progress.clone()),
    )];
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
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

/// What the merge of an accepted task did: the task is Done, with the commit its target now
/// points at, or back with its assignee with why it failed. `merge` is the merge's action, whose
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
                task_event(Actor::Daemon, plan.task, TaskEvent::Merged { commit }),
                gate::finished(merge, None),
            ];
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
