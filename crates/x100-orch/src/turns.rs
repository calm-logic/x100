//! What the start and the end of a turn write, decided from the folded state.
//!
//! A turn that ends with its agent's task neither reported nor waited on is followed by another,
//! through a nudge in the inbox, and after the daemon's set number of such turns in a row the task
//! is reported failed. The count rides on the nudge itself, so it survives a change of driver.

use std::collections::BTreeSet;

use x100_core::action::{ActionState, Request};
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::driver::{Driver, DriverEvent, PlannedReason};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::fold::{Answer, ChatItem};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, DriverId, InboxItemId, JobId, MessageId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::Actor;
use x100_core::task::TaskFailure;
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::ToolCall;

use x100_core::driver::RetireReason;
use x100_router::{Upkeep, Warm};

use crate::Shared;
use crate::ctx::Events;
use crate::ids::new_id;
use crate::route;
use crate::settle::deliver;
use crate::tools::report_failed;

/// The events that begin a turn: the branch refreshes made for it, the end of the driver's warm
/// period being called off, and the turn with the items it is given.
pub(crate) fn started(
    state: &ProjectState,
    driver: DriverId,
    given: Vec<InboxItemId>,
    refreshed: Vec<ProjectEvent>,
) -> Events {
    let mut out: Events = refreshed.into_iter().map(|e| (Actor::Daemon, e)).collect();
    if let Some(job) = warm_period_job(state, driver) {
        out.push((
            Actor::Daemon,
            ProjectEvent::Job {
                job,
                event: JobEvent::Cancelled { by: Actor::Daemon },
            },
        ));
    }
    out.push((
        Actor::Daemon,
        ProjectEvent::Driver {
            driver,
            event: DriverEvent::TurnStarted { given },
        },
    ));
    out
}

/// The job that ends `driver`'s warm period, while it can still fire.
pub(crate) fn warm_period_job(state: &ProjectState, driver: DriverId) -> Option<JobId> {
    state.jobs().find_map(|j| {
        let ours = matches!(
            j.job.does,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver: d }) if d == driver
        );
        (ours && matches!(j.state, JobState::Scheduled { .. })).then_some(j.job.id)
    })
}

/// What a turn that completed leaves to record.
pub(crate) struct Close {
    pub agent: AgentId,
    pub driver: DriverId,
    pub record: Option<Driver>,
    /// Every task the driver has had a turn on.
    pub carried: BTreeSet<TaskId>,
    pub given: Vec<InboxItemId>,
    /// [`waits_opened`] for the driver as the turn began.
    pub waits_before: usize,
    pub checkpoint: Option<CommitId>,
    pub limit: u32,
    /// The driver works in the scratch directory, from before the project had code.
    pub scratch: bool,
}

/// What becomes of a driver whose turn completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    /// It is warm, for its agent's next turn.
    Warm,
    /// The router ended it with the turn.
    Retired,
    /// Its agent is mid-task and it should not go on: it is handing off, and its last turn
    /// follows at once.
    HandOff(PlannedReason),
}

/// The end of a turn, and what becomes of its driver. Decided in the same append as the turn's
/// end, so the log never shows warm a driver the router had already ended. A driver whose agent
/// carries on with its task, and that should not go on, hands off instead of retiring: its turn
/// may have left the progress note behind the work, and a last turn brings it up to date.
pub(crate) fn close(
    shared: &Shared,
    state: &ProjectState,
    clock: &dyn Clock,
    c: Close,
) -> (Events, After) {
    let warm = Warm {
        driver: c.driver,
        carried: c.carried,
        accepted: false,
    };
    let set_up = state.project().is_some_and(|p| p.code_dir.is_some());
    let waited = waits_opened(state, c.driver) > c.waits_before;
    let carries_on = carries_on(state, c.agent, &c.given, waited, c.limit);
    let hand_off = carries_on
        .then(|| route::hand_off_in(shared, state, c.driver, clock.now()))
        .flatten();
    let end: Option<RetireReason> = match route::upkeep_in(shared, state, &warm, clock.now()) {
        // It cannot move into the code directory, so the agent's next turn is on a new driver.
        _ if c.scratch && set_up => Some(RetireReason::ProjectSetUp),
        _ if hand_off.is_some() => None,
        Upkeep::End(why) => Some(why),
        Upkeep::Keep => None,
    };
    let warm_until = match (end.is_some() || hand_off.is_some(), &c.record) {
        (true, _) => None,
        (false, Some(r)) => Some(
            shared
                .daemon
                .with_state(|d| x100_router::warm_until(d, r, clock.now())),
        ),
        (false, None) => Some(clock.now() + x100_router::DEFAULT_WARM),
    };
    let ending = Ending {
        agent: c.agent,
        driver: c.driver,
        given: c.given,
        waited,
        checkpoint: c.checkpoint,
        warm_until,
        limit: c.limit,
    };
    let mut events = ended(state, clock, ending);
    let driver = c.driver;
    let after = match (end, hand_off) {
        (Some(why), _) => {
            let event = DriverEvent::Retired(why);
            events.push((Actor::Daemon, ProjectEvent::Driver { driver, event }));
            After::Retired
        }
        (None, Some(reason)) => {
            let event = DriverEvent::HandoffStarted(reason);
            events.push((Actor::Daemon, ProjectEvent::Driver { driver, event }));
            After::HandOff(reason)
        }
        (None, None) => After::Warm,
    };
    (events, after)
}

/// The end of a planned handoff's last turn: the work checkpointed and the driver ended. Its
/// agent's items wait for the next driver, and the turn is not counted as one without progress,
/// since all it was asked to do was write its note.
pub(crate) fn last_turn_ended(
    state: &ProjectState,
    agent: AgentId,
    driver: DriverId,
    checkpoint: Option<CommitId>,
) -> Events {
    let mut out: Events = checkpoint
        .map(|commit| (Actor::Daemon, ProjectEvent::Checkpointed { agent, commit }))
        .into_iter()
        .collect();
    out.push((
        Actor::Daemon,
        ProjectEvent::Driver {
            driver,
            event: DriverEvent::TurnEnded,
        },
    ));
    if let Some(job) = warm_period_job(state, driver) {
        let event = JobEvent::Cancelled { by: Actor::Daemon };
        out.push((Actor::Daemon, ProjectEvent::Job { job, event }));
    }
    out
}

/// Whether the agent carries on with its task after a turn given `given`: it has the task open,
/// neither reported nor waited on, and is not yet past the limit of such turns.
fn carries_on(
    state: &ProjectState,
    agent: AgentId,
    given: &[InboxItemId],
    waited: bool,
    limit: u32,
) -> bool {
    unfinished(state, agent, waited)
        .is_some_and(|task| nudged(state, agent, given, task) + 1 < limit)
}

/// The agent's current task if a turn that just ended left it neither reported nor waited on. A
/// task that has not reached the agent yet, such as the one setting the project up just opened,
/// brings its own turn, so it is not one of these. A turn that `waited` did wait, even if its wait
/// is closed by now: what it waited for came before the turn ended, and is in the inbox for the
/// next one.
fn unfinished(state: &ProjectState, agent: AgentId, waited: bool) -> Option<TaskId> {
    let a = state.agent(agent)?;
    let task = state.current_task(agent)?.task.id;
    let to_come = a
        .inbox
        .waiting()
        .any(|i| a.items.get(&i) == Some(&InboxItem::Task { task }));
    (!waited && a.waits.is_empty() && !to_come).then_some(task)
}

/// How many waits `driver`'s calls have opened so far. Counted at both ends of a turn, it says
/// whether the turn waited, which the waits open at its end cannot: one that what it waited for
/// has already closed is gone from them.
pub(crate) fn waits_opened(state: &ProjectState, driver: DriverId) -> usize {
    state
        .actions()
        .filter(|a| a.state == ActionState::CarriedOut)
        .filter(|a| {
            matches!(&a.action.request,
                Request::Tool { driver: d, call: ToolCall::Wait { .. } } if *d == driver)
        })
        .count()
}

/// A turn that completed.
pub(crate) struct Ending {
    pub agent: AgentId,
    pub driver: DriverId,
    pub given: Vec<InboxItemId>,
    /// The turn opened a wait.
    pub waited: bool,
    pub checkpoint: Option<CommitId>,
    /// When the driver's warm period ends: its model's cache lifetime from now. `None` when it
    /// ends with this turn.
    pub warm_until: Option<Timestamp>,
    /// Turns in a row without a report or a wait before the task is reported failed.
    pub limit: u32,
}

pub(crate) fn ended(state: &ProjectState, clock: &dyn Clock, e: Ending) -> Events {
    let mut out = Vec::new();
    if let Some(commit) = e.checkpoint {
        out.push((
            Actor::Daemon,
            ProjectEvent::Checkpointed {
                agent: e.agent,
                commit,
            },
        ));
    }
    out.push((
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: e.driver,
            event: DriverEvent::TurnEnded,
        },
    ));
    if let Some(a) = state.agent(e.agent) {
        let mut closed: Option<TaskId> = None;
        if let Some(task) = unfinished(state, e.agent, e.waited) {
            let turns = nudged(state, e.agent, &e.given, task) + 1;
            if turns >= e.limit {
                let summary = format!(
                    "{turns} turns in a row ended with the task neither reported nor waited on."
                );
                let failure = TaskFailure::NoProgress { turns };
                out.extend(report_failed(state, clock, task, failure, summary));
                closed = Some(task);
            } else {
                out.push(deliver(clock, e.agent, InboxItem::Nudge { task, turns }));
            }
        }
        let open = a.open_tasks.iter().any(|t| Some(*t) != closed);
        let woken = match unanswered(state, e.agent, &e.given) {
            Some((messages, turns)) if turns >= e.limit => {
                out.push(route::notice(clock, not_answered(state, &messages)));
                false
            }
            Some((messages, turns)) => {
                let what = InboxItem::Unanswered { messages, turns };
                out.push(deliver(clock, e.agent, what));
                true
            }
            None => false,
        };
        // After `TurnEnded` the inbox holds only what waits for a turn, since this turn's items
        // are then handled.
        let nothing_waiting = a.inbox.waiting().next().is_none();
        // An agent woken from its waits that did not wait again still has them open.
        let next = if !a.waits.is_empty() {
            Some(AgentEvent::StillWaiting)
        } else {
            (!open).then_some(AgentEvent::WentIdle)
        };
        let idle = a.state == AgentState::Working && nothing_waiting && !woken;
        if let Some(event) = next.filter(|_| idle) {
            out.push((
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: e.agent,
                    event,
                },
            ));
        }
    }
    if let Some(at) = e.warm_until {
        let job = Job {
            id: new_id(clock, JobId::new),
            when: Schedule::Once { at },
            does: ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver: e.driver }),
        };
        out.push((Actor::Daemon, ProjectEvent::JobScheduled(job)));
    }
    out
}

/// The builder's messages a turn of the chief's was given, read and left neither answered nor
/// taken up as work, with the count of turns in a row that left them so. Only messages the turn
/// was given are judged, so a message from before, in a log an earlier build wrote, is never
/// brought up again; one that arrived during the turn waits for the turn it is given to. A chief
/// that holds a task, a reflection aside, has taken the message into that work, whose report
/// answers it.
fn unanswered(
    state: &ProjectState,
    agent: AgentId,
    given: &[InboxItemId],
) -> Option<(Vec<MessageId>, u32)> {
    let project = state.project()?;
    let a = state.agent(agent)?;
    // A reflection is the chief's own, about the team: holding one takes up nothing the builder
    // asked for.
    let holds_work = a
        .open_tasks
        .iter()
        .any(|t| state.reflection_of(*t).is_none());
    if project.ceo != agent || holds_work {
        return None;
    }
    let mut before = 0;
    let mut messages: Vec<MessageId> = Vec::new();
    for item in given.iter().filter_map(|i| a.items.get(i)) {
        match item {
            InboxItem::Message { message } => messages.push(*message),
            InboxItem::Unanswered { messages: m, turns } => {
                before = before.max(*turns);
                messages.extend(m);
            }
            _ => {}
        }
    }
    // In the order the builder wrote them: ids made in the same millisecond do not sort so.
    let place = |m: &MessageId| {
        state
            .chat()
            .iter()
            .position(|c| c.item == ChatItem::Message(*m))
    };
    messages.sort_by_key(place);
    messages.dedup();
    messages.retain(|m| state.message(*m).is_some_and(|r| r.answer == Answer::Read));
    (!messages.is_empty()).then_some((messages, before + 1))
}

/// The chat's notice that the chief stopped without answering, in the builder's words.
fn not_answered(state: &ProjectState, messages: &[MessageId]) -> String {
    let quoted: Vec<String> = messages
        .iter()
        .filter_map(|m| state.message(*m))
        .map(|m| format!("\"{}\"", clip(&m.message.body)))
        .collect();
    format!(
        "The chief ended its turns without answering {}. Ask again, or see the Log for what it \
         did.",
        quoted.join(" and ")
    )
}

/// The first line of a message, cut short, to name it in a notice.
fn clip(body: &str) -> String {
    const CHARS: usize = 80;
    let line = body.lines().next().unwrap_or_default();
    match line.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

/// How many turns in a row had already ended without progress on `task`, as the nudge this turn
/// was given says.
fn nudged(state: &ProjectState, agent: AgentId, given: &[InboxItemId], task: TaskId) -> u32 {
    let Some(a) = state.agent(agent) else {
        return 0;
    };
    given
        .iter()
        .filter_map(|i| match a.items.get(i) {
            Some(InboxItem::Nudge { task: t, turns }) if *t == task => Some(*turns),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}
