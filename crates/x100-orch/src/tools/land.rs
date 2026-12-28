use x100_core::event::ProjectEvent;
use x100_core::evidence::Shown;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::review::ChangeSummary;
use x100_core::run::Lease;
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, Verdict};
use x100_core::time::Clock;

use super::work::{delegated_parent, review_opened, task_event};
use super::{At, MergePlan, Plan, Refusal};
use crate::ctx::Events;
use crate::ids::new_id;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Landing {
    pub task: TaskId,
    pub run: RunId,
    pub title: String,
    pub summary: String,
    pub paths: Vec<String>,
    pub opened: Events,
}

pub(super) fn land(
    at: &At,
    title: &str,
    summary: &str,
    paths: &[String],
    task: Option<TaskId>,
    parent: Option<TaskId>,
) -> Result<Plan, Refusal> {
    let me = at.id();
    let (title, summary) = (title.trim(), summary.trim());
    if title.is_empty() || summary.is_empty() {
        return Err("say what you land in `title`, and what you did in `summary`".into());
    }
    let lease: Lease = at.ctx.lease.ok_or("you have no run to land work from")?;
    let mut opened = Events::new();
    let id = match task {
        Some(id) => {
            at.held_task(id)?;
            if !at.state.is_a_landing_of(me, id) {
                return Err(format!(
                    "task {id} is not a landing of yours that came back: leave `task` out to land \
                     new work under it, and `report` it once all its work is on main"
                ));
            }
            id
        }
        None => {
            let parent = parent_of_landing(at, parent)?;
            let id = new_id(at.ctx.clock, TaskId::new);
            let mut assignment = Assignment::new(
                Party::Agent(me),
                me,
                crate::builder::builder_effort(at.state),
            );
            assignment.parent_run = Some(lease.run);
            opened.push((
                Actor::Agent(me),
                ProjectEvent::TaskOpened {
                    task: Task {
                        id,
                        title: title.to_owned(),
                        ask: summary.to_owned(),
                        part: None,
                        conversation: at.conversation(),
                        raised_by: Party::Agent(me),
                        attachments: Vec::new(),
                        parent: Some(parent),
                        specs: Vec::new(),
                        codebases: Vec::new(),
                    },
                    opening: Opening::Delegated(assignment),
                },
            ));
            id
        }
    };
    Ok(Plan {
        land: Some(Landing {
            task: id,
            run: lease.run,
            title: title.to_owned(),
            summary: summary.to_owned(),
            paths: only(paths)?,
            opened,
        }),
        ..Plan::default()
    })
}

fn parent_of_landing(at: &At, parent: Option<TaskId>) -> Result<TaskId, Refusal> {
    let me = at.id();
    let reviews: Vec<_> = at.state.reviews_under_way(me).collect();
    if let Some(named) = parent
        && let Some(review) = reviews
            .iter()
            .find(|r| r.task.id == named || r.reviews == Some(named))
    {
        return Ok(review.task.id);
    }
    let refused = match delegated_parent(at, parent) {
        Ok(parent) => return Ok(parent),
        Err(refused) => refused,
    };
    let reflects = |t: TaskId| at.state.reflection_of(t).is_some();
    let holds_work = at
        .me
        .open_tasks
        .iter()
        .any(|t| !reflects(*t) && !at.state.is_a_landing_of(me, *t));
    if parent.is_some() || holds_work || at.lease_task().is_some_and(reflects) {
        return Err(refused);
    }
    match reviews.as_slice() {
        [] => Err(refused),
        [one] if !at.state.builder_wrote_since(one.opened) => Ok(one.task.id),
        some => {
            let named: Vec<String> = some
                .iter()
                .map(|r| format!("{} ({})", r.task.id, r.task.title))
                .collect();
            Err(format!(
                "{refused} If this is a fix to work you delivered that is being reviewed, name \
                 that review as `parent` and it goes with it: {}.",
                named.join(", ")
            ))
        }
    }
}

fn only(paths: &[String]) -> Result<Vec<String>, Refusal> {
    let mut named = Vec::new();
    for path in paths {
        let path = path.trim().trim_start_matches("./").trim_end_matches('/');
        let outside = path.starts_with('/') || path.split('/').any(|part| part == "..");
        if outside {
            return Err(format!(
                "`{path}` is not a path in your working directory: name each relative to it"
            ));
        }
        if path.is_empty() || path == "." {
            return Ok(Vec::new());
        }
        named.push(path.to_owned());
    }
    if named.is_empty() {
        return Err("name what to land in `paths`: files or folders, or `.` for all".into());
    }
    Ok(named)
}

pub(crate) fn reported(
    state: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    landing: &Landing,
    change: ChangeSummary,
) -> (Events, Option<MergePlan>) {
    let task = landing.task;
    let report = Report {
        outcome: Outcome::Completed,
        summary: landing.summary.clone(),
        shown: Shown::Nothing,
        coverage: Vec::new(),
        change: Some(Box::new(change)),
    };
    let mut events = vec![task_event(
        Actor::Agent(agent),
        task,
        TaskEvent::Reported(report),
    )];
    if !state.lands_without_a_review_of_its_own(task) {
        events.extend(review_opened(state, clock, task));
        return (events, None);
    }
    events.push(task_event(
        Actor::Daemon,
        task,
        TaskEvent::Reviewed(Verdict::Accept),
    ));
    let merge = state
        .merge_key(task)
        .and_then(|key| MergePlan::of(state, key));
    (events, merge)
}
