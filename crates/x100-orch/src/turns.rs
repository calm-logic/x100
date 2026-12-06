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

pub(crate) fn warm_period_job(state: &ProjectState, driver: DriverId) -> Option<JobId> {
    state.jobs().find_map(|j| {
        let ours = matches!(
            j.job.does,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver: d }) if d == driver
        );
        (ours && matches!(j.state, JobState::Scheduled { .. })).then_some(j.job.id)
    })
}

pub(crate) struct Close {
    pub agent: AgentId,
    pub driver: DriverId,
    pub record: Option<Driver>,
    pub carried: BTreeSet<TaskId>,
    pub given: Vec<InboxItemId>,
    pub waits_before: usize,
    pub last_text: Option<String>,
    pub checkpoint: Option<CommitId>,
    pub limit: u32,
    pub observed_cache_ttl: Option<std::time::Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    Warm { until: Timestamp },
    Retired,
    HandOff(PlannedReason),
}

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
        compacted: false,
    };
    let waited = waits_opened(state, c.driver) > c.waits_before;
    let carries_on = carries_on(state, c.agent, c.driver, &c.given, waited, c.limit);
    let hand_off = carries_on
        .then(|| route::hand_off_in(shared, state, c.driver, clock.now()))
        .flatten();
    let end: Option<RetireReason> = match route::upkeep_in(shared, state, &warm, clock.now()) {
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
        .any(|i| a.inbox.wakes(i) && a.items.get(&i) == Some(&InboxItem::Task { task }));
    let answer_to_come = waited && a.inbox.has_waking_item();
    (!answer_to_come && a.waits.is_empty() && !to_come).then_some(task)
}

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

pub(crate) struct Ending {
    pub agent: AgentId,
    pub driver: DriverId,
    pub given: Vec<InboxItemId>,
    pub waited: bool,
    pub last_text: Option<String>,
    pub checkpoint: Option<CommitId>,
    pub warm_until: Option<Timestamp>,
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
        let nothing_waiting = !a.inbox.has_waking_item();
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

fn unanswered(
    state: &ProjectState,
    agent: AgentId,
    given: &[InboxItemId],
) -> Option<(Vec<MessageId>, u32)> {
    let project = state.project()?;
    let a = state.agent(agent)?;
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

fn not_answered(state: &ProjectState, messages: &[MessageId]) -> String {
    let quoted: Vec<String> = messages
        .iter()
        .filter_map(|m| state.message(*m))
        .map(|m| format!("\"{}\"", clip(&m.message.body)))
        .collect();
    format!(
        "The project lead ended its turns without answering {}. Ask again, or see the Log for what it \
         did.",
        quoted.join(" and ")
    )
}

fn clip(body: &str) -> String {
    const CHARS: usize = 80;
    let line = body.lines().next().unwrap_or_default();
    match line.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn clip_output(body: &str) -> String {
    const CHARS: usize = 400;
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
    }
}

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
        let decided = started(b.state(), driver, Vec::new(), Vec::new()).expect("open round");
        assert!(decided.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Driver {
                event: DriverEvent::TurnStarted { .. },
                ..
            }
        )));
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
