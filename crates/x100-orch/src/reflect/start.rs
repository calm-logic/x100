use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::objective::RoundNo;
use x100_core::party::Actor;
use x100_core::signal::{ReflectEvery, Reflection, Signal, Trigger};
use x100_core::time::Clock;

use super::given;
use crate::builder::{Refused, builder_task};
use crate::ctx::{Events, ProjectCtx};
use crate::ids::new_id;
use crate::settle::deliver;

pub(crate) fn reflect(ctx: &ProjectCtx) -> Result<TaskId, Refused> {
    ctx.commit(|s, clock| match opening(s, clock, Trigger::Builder) {
        Ok((task, events)) => (events, Ok(task)),
        Err(e) => (Vec::new(), Err(e)),
    })?
}

pub(crate) fn started(
    state: &ProjectState,
    clock: &dyn Clock,
    pending: &Events,
    choose: impl FnOnce(&ProjectState) -> Option<Trigger>,
) -> Events {
    let Some(after) = folded(state, pending, clock) else {
        return Vec::new();
    };
    let Some(trigger) = choose(&after) else {
        return Vec::new();
    };
    if !wanted(&after, trigger) {
        return Vec::new();
    }
    opening(&after, clock, trigger).map_or_else(|_| Vec::new(), |(_, events)| events)
}

pub(crate) fn at_score(after: &ProjectState, round: RoundNo) -> Option<Trigger> {
    let settings = after.project()?.settings.reflection;
    if settings.when_stalled && after.stall().is_some_and(Signal::fresh) {
        Some(Trigger::Stalled { round })
    } else {
        settings.at_round_end.then_some(Trigger::RoundEnd { round })
    }
}

pub(crate) fn scheduled(state: &ProjectState, clock: &dyn Clock, pending: &Events) -> Events {
    started(state, clock, pending, |_| Some(Trigger::Schedule))
}

pub(crate) fn schedule_job(state: &ProjectState, clock: &dyn Clock) -> Events {
    let every = state
        .project()
        .map_or(ReflectEvery::Off, |p| p.settings.reflection.every)
        .interval();
    let mut kept = false;
    let mut out = Vec::new();
    for j in state.jobs() {
        let JobState::Scheduled { every: has, .. } = j.state else {
            continue;
        };
        if j.job.does != ProjectJob::Routine(ProjectRoutine::Reflect) {
            continue;
        }
        if every.is_some() && has == every && !kept {
            kept = true;
            continue;
        }
        let event = JobEvent::Cancelled { by: Actor::Daemon };
        out.push((
            Actor::Daemon,
            ProjectEvent::Job {
                job: j.job.id,
                event,
            },
        ));
    }
    if let (Some(every), false) = (every, kept) {
        out.push((
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id: new_id(clock, JobId::new),
                when: Schedule::Every {
                    first: clock.now() + every.get(),
                    every,
                },
                does: ProjectJob::Routine(ProjectRoutine::Reflect),
            }),
        ));
    }
    out
}

fn wanted(s: &ProjectState, trigger: Trigger) -> bool {
    let Some(settings) = s.project().map(|p| p.settings.reflection) else {
        return false;
    };
    let on = match trigger {
        Trigger::Builder => true,
        Trigger::RoundEnd { .. } => settings.at_round_end,
        Trigger::Stalled { .. } => settings.when_stalled,
        Trigger::Accepted { .. } => settings.after_accepted,
        Trigger::Schedule => settings.every != ReflectEvery::Off,
    };
    on && s.new_signals().any(Signal::fresh)
}

fn opening(
    s: &ProjectState,
    clock: &dyn Clock,
    trigger: Trigger,
) -> Result<(TaskId, Events), Refused> {
    let p = s
        .project()
        .ok_or_else(|| Refused::NotFound("the project has no project lead".into()))?;
    if s.is_paused() {
        return Err(Refused::WrongState(
            "the project is paused, so the project lead starts nothing: resume it, then ask again"
                .into(),
        ));
    }
    if let Some(open) = s.open_reflection() {
        let task = open.reflection.task;
        return Err(Refused::WrongState(if s.stop_covering(task).is_some() {
            format!(
                "the project lead's reflection, {task}, is stopped: start it again from the list of \
                 what needs you, and the next reflection starts once it reports"
            )
        } else {
            format!(
                "the project lead is still reflecting, on {task}: the next reflection starts once it \
                 reports"
            )
        }));
    }
    let to = s.seq().map_or(1, |q| q.0);
    let from = s.reflections().last().map_or(1, |r| (r.seq.0 + 1).min(to));
    let title = given::title(s, trigger);
    let ask = given::ask(s, trigger, &title, Seq(from), Seq(to));
    let (task, (_, opened)) = builder_task(s, clock, p.lead, title, &ask, Vec::new(), None);
    let by = if trigger.automatic() {
        Actor::Daemon
    } else {
        Actor::Builder
    };
    let events = vec![
        (by, opened),
        (
            by,
            ProjectEvent::ReflectionStarted(Reflection { task, trigger }),
        ),
        deliver(clock, p.lead, InboxItem::Task { task }),
    ];
    Ok((task, events))
}

fn folded(state: &ProjectState, pending: &Events, clock: &dyn Clock) -> Option<ProjectState> {
    let mut after = state.clone();
    let mut seq = state.seq().map_or(0, |q| q.0);
    for (by, event) in pending {
        seq += 1;
        let envelope = Envelope {
            seq: Seq(seq),
            at: clock.now(),
            by: *by,
            event: event.clone(),
        };
        after.apply(&envelope).ok()?;
    }
    Some(after)
}

#[cfg(test)]
mod tests;
