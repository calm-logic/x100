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

/// The events that begin a turn: the branch refreshes made for it, the end of the agent's wait for
/// a driver if it had one, the end of the driver's warm period being called off, and the turn
/// with the items it is given. `None` when a round of the
/// objective has stopped since the turn was decided: the router decided it on what the log held
/// then, and another driver's charge can end the round before the turn is written. The same rule
/// is read again here, under the project's writer, so no turn starts in a round that has stopped;
/// its items wait, and the agent queues for the next round as it would have had the round
/// stopped first.
pub(crate) fn started(
    state: &ProjectState,
    driver: DriverId,
    given: Vec<InboxItemId>,
    refreshed: Vec<ProjectEvent>,
) -> Option<Events> {
    if state.round_stops().is_some() {
        return None;
    }
    let mut out: Events = refreshed.into_iter().map(|e| (Actor::Daemon, e)).collect();
    // An agent that waited for a driver has found one only once its turn is written: said
    // earlier, a turn that then never started left it reading as working, with nothing to bring
    // a turn and its wait's deadline called off.
    if let Some(agent) = state.driver(driver).map(|d| d.driver.agent) {
        out.extend(route::found(state, agent));
    }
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
    Some(out)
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
    /// Last non-empty redacted text from the turn, for a failure summary if the task gives up.
    pub last_text: Option<String>,
    pub checkpoint: Option<CommitId>,
    pub limit: u32,
    /// The driver works in the scratch directory, from before the project had code.
    pub scratch: bool,
    /// Longer cache TTL observed from provider usage (for example 1h when `cache_write_long > 0`).
    pub observed_cache_ttl: Option<std::time::Duration>,
}

/// What becomes of a driver whose turn completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    /// It is warm, for its agent's next turn, until its prompt cache expires.
    Warm { until: Timestamp },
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
    let carries_on = carries_on(state, c.agent, c.driver, &c.given, waited, c.limit);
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
    let warm_until =
        match (end.is_some() || hand_off.is_some(), &c.record) {
            (true, _) => None,
            (false, Some(r)) => Some(shared.daemon.with_state(|d| {
                x100_router::warm_until_with(d, r, clock.now(), c.observed_cache_ttl)
            })),
            (false, None) => {
                let lifetime = c.observed_cache_ttl.map_or(x100_router::DEFAULT_WARM, |o| {
                    x100_router::DEFAULT_WARM.max(o)
                });
                Some(clock.now() + lifetime)
            }
        };
    let ending = Ending {
        agent: c.agent,
        driver: c.driver,
        given: c.given,
        waited,
        last_text: c.last_text,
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
        (None, None) => After::Warm {
            until: warm_until.expect("warm_until is set when keeping warm"),
        },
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
    driver: DriverId,
    given: &[InboxItemId],
    waited: bool,
    limit: u32,
) -> bool {
    unfinished(state, agent, driver, waited)
        .is_some_and(|task| nudged(state, agent, given, task) + 1 < limit)
}

/// The agent's current task if a turn that just ended left it neither reported nor waited on. A
/// task that has not reached the agent yet, such as the one setting the project up just opened,
/// brings its own turn, so it is not one of these. A turn that `waited` did wait, even if its wait
/// is closed by now, while what it waited for is in the inbox for the next turn. A wait held and
/// answered inside the turn gave the turn what came, so nothing is left to bring the next one: a
/// turn that read it and ended without a report or another wait left its task like any other.
/// Counting it as waiting left an agent idle for ever with its task open
/// (tsk_01M8JJVSTY92NFNZE6SKAFR9BD). For a driver pinned to a specific task (under
/// `max_concurrency > 1`), only that task is checked so another concurrent task does not get
/// nudged by mistake.
fn unfinished(
    state: &ProjectState,
    agent: AgentId,
    driver: DriverId,
    waited: bool,
) -> Option<TaskId> {
    let a = state.agent(agent)?;
    let pinned = state.driver(driver).and_then(|d| d.driver.task);
    let task = match pinned {
        Some(t) => a.open_tasks.contains(&t).then_some(t)?,
        None => state.current_task(agent)?.task.id,
    };
    let to_come = a
        .inbox
        .waiting()
        .any(|i| a.items.get(&i) == Some(&InboxItem::Task { task }));
    // A queued change may have selected another task since this turn started. The agent must
    // hear the new work order before its next task can be judged as stalled.
    let changed_to_come = a.inbox.waiting().any(|i| {
        matches!(a.items.get(&i), Some(InboxItem::PriorityChanged { task, .. }) if a.open_tasks.contains(task) && pinned.is_none_or(|own| own == *task))
    });
    let answer_to_come = waited && a.inbox.waiting().next().is_some();
    (!answer_to_come && a.waits.is_empty() && !to_come && !changed_to_come).then_some(task)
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
    /// Last non-empty redacted text from the turn, included when the task fails for no progress.
    pub last_text: Option<String>,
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
        if let Some(task) = unfinished(state, e.agent, e.driver, e.waited) {
            let turns = nudged(state, e.agent, &e.given, task) + 1;
            if turns >= e.limit {
                let mut summary = format!(
                    "{turns} turns in a row ended with the task neither reported nor waited on."
                );
                if let Some(text) = e.last_text.as_deref() {
                    let snippet = clip_output(text);
                    if !snippet.is_empty() {
                        summary.push_str(&format!(" Last output: {snippet}"));
                    }
                }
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

/// The agent's last text collapsed to one line and bounded, so a delegator sees why a worker
/// stalled without flooding the report.
fn clip_output(body: &str) -> String {
    const CHARS: usize = 400;
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_priority_notification_not_yet_given_is_not_counted_as_a_stalled_turn() {
        use x100_core::capacity::Priority;
        use x100_core::testing::LogBuilder;
        for priority in [Priority::Urgent, Priority::Later] {
            let f = fernleaf();
            let mut b = LogBuilder::after(f.log);
            let driver = *b.state().agent(f.backend).unwrap().drivers.last().unwrap();
            assert_eq!(b.state().driver(driver).unwrap().driver.task, None);
            let mut next = b.state().task(f.api).unwrap().task.clone();
            next.id = TaskId::from_u128(0xabcd);
            let assignment = b
                .state()
                .task(f.api)
                .unwrap()
                .state
                .assignment()
                .unwrap()
                .clone();
            b.push(
                Actor::Agent(f.tech),
                ProjectEvent::TaskOpened {
                    task: next,
                    opening: x100_core::task::Opening::Delegated(assignment),
                },
            );
            assert_eq!(unfinished(b.state(), f.backend, driver, false), Some(f.api));
            b.push(
                Actor::Builder,
                ProjectEvent::Task {
                    task: f.api,
                    event: TaskEvent::PrioritySet(priority),
                },
            );
            assert!(unfinished(b.state(), f.backend, driver, false).is_some());
            let what: InboxItem = serde_json::from_value(serde_json::json!({ "priority_changed": {
                "task": f.api, "by": "builder", "before": "normal", "priority": priority
            } }))
            .unwrap();
            b.push(
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: f.backend,
                    event: AgentEvent::Delivered {
                        item: InboxItemId::from_u128(0xfeed),
                        what,
                    },
                },
            );
            assert_eq!(
                unfinished(b.state(), f.backend, driver, false),
                None,
                "the new order must reach its next turn before its next task can stall"
            );
        }
    }

    /// tsk_01M8J21K21AWCJDCW1KP2QWSP6: a turn is decided on what the log holds, and written
    /// later by its driver's task, by which time another driver's charge may have spent the
    /// round. Read again at the write, the round's end holds the turn: nothing is written, and
    /// the driver tells its loop, which queues the agent for the next round.
    #[test]
    fn no_turn_starts_in_a_round_a_charge_has_ended() {
        use std::time::Duration;
        use x100_core::money::Money;
        use x100_core::objective::{Direction, Objective, Round, RoundEnd, RoundEvent, RoundNo};
        use x100_core::testing::LogBuilder;

        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let driver = b
            .state()
            .agent(f.backend)
            .and_then(|a| a.drivers.last().copied())
            .expect("backend has a driver");
        b.push(
            Actor::Builder,
            ProjectEvent::ObjectiveSet {
                objective: Objective {
                    command: "cat score".into(),
                    dir: "".into(),
                    direction: Direction::Higher,
                    eval_limit: Duration::from_secs(60),
                    round_budget: Money::from_dollars(1),
                    round_time: None,
                    network: false,
                },
                hidden: "/data/p/objective".into(),
            },
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::RoundOpened(Round {
                number: RoundNo(1),
                budget: Money::from_dollars(1),
                time: None,
            }),
        );
        // Decided while the round was open: the turn would start.
        let decided = started(b.state(), driver, Vec::new(), Vec::new()).expect("open round");
        assert!(decided.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Driver {
                event: DriverEvent::TurnStarted { .. },
                ..
            }
        )));
        // Another driver's charge spends the round before this turn is written.
        b.push(
            Actor::Daemon,
            ProjectEvent::Round {
                round: RoundNo(1),
                event: RoundEvent::Ended(RoundEnd::Budget),
            },
        );
        assert_eq!(started(b.state(), driver, Vec::new(), Vec::new()), None);
    }
    use x100_core::event::{Envelope, Seq};
    use x100_core::task::{Outcome, TaskEvent};
    use x100_core::testing::fernleaf;
    use x100_core::time::FakeClock;

    #[test]
    fn no_progress_failure_report_carries_the_agents_last_output() {
        let f = fernleaf();
        let mut state = ProjectState::fold(&f.log).expect("fernleaf folds");
        let clock = FakeClock::new(f.log.last().unwrap().at);
        let agent = f.backend;
        let task = f.api;
        let driver = state
            .agent(agent)
            .and_then(|a| a.drivers.last().copied())
            .expect("backend has a driver");
        // Put a nudge(turns = 2) into the agent's inbox so the next ended turn hits limit = 3.
        let nudge_id = InboxItemId::from_u128(0xdead_beef);
        let seq = Seq(state.seq().unwrap().0 + 1);
        state
            .apply(&Envelope {
                seq,
                at: clock.now(),
                by: Actor::Daemon,
                event: ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered {
                        item: nudge_id,
                        what: InboxItem::Nudge { task, turns: 2 },
                    },
                },
            })
            .expect("deliver nudge");
        let events = ended(
            &state,
            &clock,
            Ending {
                agent,
                driver,
                given: vec![nudge_id],
                waited: false,
                last_text: Some(
                    "Command host failed:\n  /home/ant/.local/bin/codex-code-mode-host is missing."
                        .into(),
                ),
                checkpoint: None,
                warm_until: None,
                limit: 3,
            },
        );
        let report = events
            .iter()
            .find_map(|(_, ev)| match ev {
                ProjectEvent::Task {
                    task: t,
                    event: TaskEvent::Reported(r),
                } if *t == task => Some(r),
                _ => None,
            })
            .expect("task reported failed");
        assert!(matches!(
            report.outcome,
            Outcome::Failed(TaskFailure::NoProgress { turns: 3 })
        ));
        assert!(
            report.summary.contains("codex-code-mode-host is missing."),
            "failure summary should carry last output: {}",
            report.summary
        );
    }
}
