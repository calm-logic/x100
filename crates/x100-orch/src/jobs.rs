use x100_core::agent::{Agent, AgentState};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::Tier;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, ProjectJob, ProjectRoutine};
use x100_core::party::{Actor, Party};
use x100_core::run::{Run, RunPurpose};
use x100_core::task::{Assignment, Opening, Task};
use x100_core::time::{Clock, Timestamp};

use crate::ctx::Events;
use crate::ids::new_id;
use crate::route;
use crate::settle::{deliver, settle};

pub(crate) fn fired(
    state: &ProjectState,
    daemon: &DaemonState,
    clock: &dyn Clock,
    job: &Job<ProjectJob>,
    at: Timestamp,
) -> Events {
    let firing = ProjectEvent::Job {
        job: job.id,
        event: JobEvent::Fired { at },
    };
    let mut out = settle(state, &vec![(Actor::Daemon, firing)], clock);
    let Some(project) = state.project() else {
        return out;
    };
    let live = |a: AgentId| {
        state
            .agent(a)
            .is_some_and(|r| r.state != AgentState::Retired)
    };
    match &job.does {
        ProjectJob::Wake { agent, note, .. } => {
            if live(*agent) {
                let what = InboxItem::Job {
                    job: job.id,
                    note: note.clone(),
                };
                out.push(deliver(clock, *agent, what));
            }
        }
        ProjectJob::Delegate {
            conversation,
            scheduled_by,
            name,
            reuse,
            title,
            ask,
            effort,
            parent,
            parent_tier,
        } => {
            if live(*scheduled_by) {
                let parent_run = fired_parent(state, *scheduled_by);
                match refused(state, *scheduled_by, *reuse, parent_run) {
                    Some(why) => {
                        let note =
                            format!("Your scheduled delegation of \"{title}\" did not run: {why}");
                        let what = InboxItem::Job { job: job.id, note };
                        out.push(deliver(clock, *scheduled_by, what));
                    }
                    None => out.extend(delegated(
                        state,
                        clock,
                        *scheduled_by,
                        (name, *reuse),
                        (title, ask),
                        project.settings.effort.clamp(*effort),
                        (parent.filter(|p| state.task(*p).is_some()), parent_run),
                        *parent_tier,
                        *conversation,
                    )),
                }
            }
        }
        ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent }) => {
            out.extend(route::deadline_passed(state, daemon, clock, *agent));
        }
        ProjectJob::Routine(ProjectRoutine::Watchdog) => {
            let limits = crate::watchdog::Limits::of(daemon.settings());
            let found = crate::watchdog::tick(state, clock, limits);
            if found.is_empty() {
                out.extend(crate::watchdog::armed(state, clock, limits));
            }
            out.extend(found);
        }
        ProjectJob::Routine(ProjectRoutine::Reflect) => {
            let reflection = crate::reflect::scheduled(state, clock, &out);
            out.extend(reflection);
        }
        ProjectJob::Routine(
            ProjectRoutine::WaitDeadline { .. }
            | ProjectRoutine::AfterMerge
            | ProjectRoutine::EndWarmPeriod { .. }
            | ProjectRoutine::RetryHeld { .. },
        ) => {}
    }
    out
}

fn fired_parent(state: &ProjectState, by: AgentId) -> Option<RunId> {
    let lead_run = || state.project().and_then(|p| state.latest_run(p.lead));
    state
        .latest_run(by)
        .filter(|r| r.is_open())
        .or_else(lead_run)
        .map(|r| r.run.id)
}

fn refused(
    state: &ProjectState,
    by: AgentId,
    reuse: Option<RunId>,
    parent_run: Option<RunId>,
) -> Option<String> {
    let busy = reuse.and_then(|run| {
        state
            .reuse_refused(by, run)
            .map(|why| crate::tools::reuse_refusal(run, why))
    });
    busy.or_else(|| state.over_bounds(parent_run).map(|over| over.words()))
}

#[allow(clippy::too_many_arguments)]
fn delegated(
    state: &ProjectState,
    clock: &dyn Clock,
    by: AgentId,
    (name, reuse): (&str, Option<RunId>),
    (title, ask): (&str, &str),
    effort: Effort,
    (parent, parent_run): (Option<TaskId>, Option<RunId>),
    parent_tier: Option<Tier>,
    conversation: Option<x100_core::id::MessageId>,
) -> Events {
    let continued = reuse.and_then(|run| state.run(run)).map(|r| r.run.agent);
    let agent = continued.unwrap_or_else(|| new_id(clock, AgentId::new));
    let id = new_id(clock, TaskId::new);
    let task = Task {
        id,
        title: title.to_owned(),
        ask: ask.to_owned(),
        part: None,
        conversation,
        raised_by: Party::Agent(by),
        attachments: Vec::new(),
        parent,
        specs: Vec::new(),
        codebases: Vec::new(),
    };
    let mut assignment = Assignment::new(Party::Agent(by), agent, effort);
    assignment.parent_tier = parent_tier;
    assignment.parent_run = parent_run;
    assignment.reuse = reuse.filter(|_| continued.is_some());
    let run = Run {
        id: new_id(clock, RunId::new),
        agent,
        purpose: RunPurpose::Work,
        task: Some(id),
        parent: parent_run,
        continues: assignment.reuse,
    };
    let added = continued.is_none().then(|| {
        (
            Actor::Daemon,
            ProjectEvent::AgentAdded(Agent {
                id: agent,
                name: name.to_owned(),
            }),
        )
    });
    added
        .into_iter()
        .chain([
            (
                Actor::Agent(by),
                ProjectEvent::TaskOpened {
                    task,
                    opening: Opening::Delegated(assignment),
                },
            ),
            (Actor::Daemon, ProjectEvent::RunOpened(run)),
            deliver(clock, agent, InboxItem::Task { task: id }),
        ])
        .collect()
}
