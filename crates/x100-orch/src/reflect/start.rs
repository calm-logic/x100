//! When a reflection starts: when the builder presses Reflect now, and by itself on the triggers
//! the builder leaves on. Each decides from the folded state alone.
//!
//! A reflection is a task the chief holds beside any other, never the builder's task, so the
//! builder's next message reaches the chief and a round opens its task as they would without it.
//! It opens at the top of the tree naming no spec, which no agent's tool can do. One that
//! starts by itself needs its trigger on, no reflection still open, and at least one signal since
//! the last one started, so a quiet project spends nothing on it.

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

/// Reflect now: the builder gives the chief a reflection over the work since the last one. Refused
/// before the project is set up, and while a reflection is still open. Blocks.
pub(crate) fn reflect(ctx: &ProjectCtx) -> Result<TaskId, Refused> {
    ctx.commit(|s, clock| match opening(s, clock, Trigger::Builder) {
        Ok((task, events)) => (events, Ok(task)),
        Err(e) => (Vec::new(), Err(e)),
    })?
}

/// The reflection that starts once `pending` is appended, if one does: `choose` names its trigger
/// from the state they leave, or `None`. The events go in the same append, after `pending`.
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

/// The trigger a round's score starts a reflection on: the stall, if the best score has not
/// improved over two scored rounds, nor over two more since a reflection was told of it, and
/// that trigger is on; or else the round's end. Both at once make one reflection, the stall's,
/// since its ask says what a stall usually needs.
pub(crate) fn at_score(after: &ProjectState, round: RoundNo) -> Option<Trigger> {
    let settings = after.project()?.settings.reflection;
    if settings.when_stalled && after.stall().is_some_and(Signal::fresh) {
        Some(Trigger::Stalled { round })
    } else {
        settings.at_round_end.then_some(Trigger::RoundEnd { round })
    }
}

/// The builder's schedule fired: the chief reflects if there is anything new.
pub(crate) fn scheduled(state: &ProjectState, clock: &dyn Clock, pending: &Events) -> Events {
    started(state, clock, pending, |_| Some(Trigger::Schedule))
}

/// The events that bring the scheduled reflection job in line with the builder's setting: one
/// repeating job at the set interval, or none. Safe to run at any time, so it runs when the
/// setting changes and when the project is attached, which covers a daemon that stopped between
/// the two.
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

/// Whether a reflection starting by itself on `trigger` should: its trigger is on, and something
/// happened since the last one. A stall a reflection was told of too recently is not something
/// new: a flat score alone reflects only every [`x100_core::signal::STALL_ROUNDS`] rounds.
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

/// The reflection task, its record and the chief told, over the signals since the last one.
fn opening(
    s: &ProjectState,
    clock: &dyn Clock,
    trigger: Trigger,
) -> Result<(TaskId, Events), Refused> {
    let p = s
        .project()
        .ok_or_else(|| Refused::NotFound("the project has no chief".into()))?;
    if !p.is_set_up() || p.code_dir.is_none() {
        return Err(Refused::WrongState(
            "the project is not set up yet, so there is no work to reflect on".into(),
        ));
    }
    // A paused project starts nothing, a reflection included. A trigger that falls due in the
    // pause starts none: its signals wait for the next reflection, and the schedule's job is held
    // and fires once on resume.
    if s.is_paused() {
        return Err(Refused::WrongState(
            "the project is paused, so the chief starts nothing: resume it, then ask again".into(),
        ));
    }
    if let Some(open) = s.open_reflection() {
        let task = open.reflection.task;
        return Err(Refused::WrongState(if s.stop_covering(task).is_some() {
            format!(
                "the chief's reflection, {task}, is stopped: start it again from the list of \
                 what needs you, and the next reflection starts once it reports"
            )
        } else {
            format!(
                "the chief is still reflecting, on {task}: the next reflection starts once it \
                 reports"
            )
        }));
    }
    let to = s.seq().map_or(1, |q| q.0);
    let from = s.reflections().last().map_or(1, |r| (r.seq.0 + 1).min(to));
    let title = given::title(s, trigger);
    let ask = given::ask(s, trigger, &title, Seq(from), Seq(to));
    let (task, (_, opened)) = builder_task(s, clock, p.ceo, title, &ask, Vec::new(), None);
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
        deliver(clock, p.ceo, InboxItem::Task { task }),
    ];
    Ok((task, events))
}

/// The state once `pending` is appended, as the fold will see it. `None` if they do not fold,
/// which the append would refuse anyway.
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
