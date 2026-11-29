//! Where the orchestrator asks the router, and what it records of the answers: the wait for a
//! driver, its deadline and who is told, the charge for a turn and the notices it causes,
//! cool-offs, and what harnesses report of their logins' usage windows. The rules themselves are
//! all in `x100-router`.
//!
//! What a refusal comes to is [`DriverWait::of`], which the list of what needs the builder asks
//! too. Queued work (a usage window, the machine's room, a cap, a cool-off) waits with the time it
//! is expected to start, and the daemon starts it when capacity frees, in the order of
//! [`x100_router::Rank`]. Its parent is not woken to hear of it, since a lead's turn to say
//! "noted" would spend the very window the queue waits for. The round's end tells nobody either.
//! Every other refusal (a budget, a blocked harness, nothing allowed, no effort in range) needs
//! someone to decide something, so the parent is told.

use std::collections::BTreeSet;

use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::capacity::{Account, UsageWindow};
use x100_core::driver::{Driver, DriverWait, Incompatible, PlannedReason, Purpose};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{Blocked, HarnessModel, ProviderFailure};
use x100_core::id::{AgentId, DriverId, HarnessId, JobId, MessageId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::ledger::{BudgetReached, CostBasis};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent, Usage};
use x100_core::party::Actor;
use x100_core::task::TaskFailure;
use x100_core::time::Clock;
use x100_router::{Choice, Decision, Ending, Need, Upkeep, Warm, World};

use crate::Shared;
use crate::ctx::{Events, ProjectCtx};
use crate::ids::new_id;
use crate::settle::deliver;
use crate::tools::{report_failed, who};

/// The router's decision, with the new driver's id and its room already taken.
pub(crate) enum Planned {
    Reuse {
        compact: bool,
    },
    Start {
        driver: DriverId,
        choice: Choice,
        ending: Option<Ending>,
    },
}

/// What the agent's next turn runs on, and the task it will be on. `failed_on` is the task the
/// agent's drivers last failed on, or none if it had none, and their harnesses and models, which
/// a new driver for the same task, or for none, avoids. Blocks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decide(
    shared: &Shared,
    ctx: &ProjectCtx,
    agent: AgentId,
    warm: Option<Warm>,
    failed_on: Option<(Option<TaskId>, BTreeSet<HarnessModel>)>,
    in_flight: bool,
    advisory_effort: Option<x100_core::effort::Effort>,
) -> (Result<Planned, Vec<Incompatible>>, Option<TaskId>) {
    let installed = shared.installed();
    let now = shared.clock.now();
    let room = (shared.room)();
    shared.fleet.allocate(|occupancy| {
        let (decision, task) = ctx.store.log.with_state(|p| {
            let task = p.current_task(agent).map(|t| t.task.id);
            let avoid = match &failed_on {
                Some((on, avoid)) if *on == task => avoid.clone(),
                _ => BTreeSet::new(),
            };
            let (model, effort) = turn_override(p, agent);
            let effort = effort.or(advisory_effort);
            let decision = shared.daemon.with_state(|d| {
                let world = World {
                    daemon: d,
                    project: p,
                    installed: &installed,
                    occupancy,
                    now,
                    room,
                };
                let need = Need {
                    agent,
                    purpose: Purpose::Work,
                    warm,
                    avoid,
                    in_flight,
                    model,
                    effort,
                };
                x100_router::choose(&world, &need).map(|decision| {
                    let slot = match &decision {
                        Decision::Start { choice, .. } => {
                            Some(x100_router::slot(d, choice.harness, choice.machine))
                        }
                        Decision::Reuse { .. } => None,
                    };
                    (decision, slot)
                })
            });
            (decision, task)
        });
        match decision {
            Ok((Decision::Reuse { compact, .. }, _)) => {
                ((Ok(Planned::Reuse { compact }), task), None)
            }
            Ok((Decision::Start { choice, ending }, slot)) => {
                let driver = new_id(&*shared.clock, DriverId::new);
                let slot = slot.expect("a start takes room");
                let planned = Planned::Start {
                    driver,
                    choice,
                    ending,
                };
                ((Ok(planned), task), Some((driver, slot)))
            }
            Err(why) => ((Err(why), task), None),
        }
    })
}

/// What becomes of a warm driver now. Blocks.
pub(crate) fn upkeep(shared: &Shared, ctx: &ProjectCtx, warm: &Warm) -> Upkeep {
    ctx.store
        .log
        .with_state(|p| upkeep_in(shared, p, warm, shared.clock.now()))
}

/// The same, over a state the caller holds, as a turn's end does inside its append.
pub(crate) fn upkeep_in(
    shared: &Shared,
    project: &ProjectState,
    warm: &Warm,
    now: x100_core::time::Timestamp,
) -> Upkeep {
    let installed = shared.installed();
    let occupancy = Default::default();
    shared.daemon.with_state(|d| {
        let world = World {
            daemon: d,
            project,
            installed: &installed,
            occupancy: &occupancy,
            now,
            room: None,
        };
        x100_router::upkeep(&world, warm)
    })
}

/// Why `driver`, whose agent carries on with its task, should hand the task to another driver,
/// over a state the caller holds.
pub(crate) fn hand_off_in(
    shared: &Shared,
    project: &ProjectState,
    driver: DriverId,
    now: x100_core::time::Timestamp,
) -> Option<PlannedReason> {
    let installed = shared.installed();
    let occupancy = Default::default();
    shared.daemon.with_state(|d| {
        let world = World {
            daemon: d,
            project,
            installed: &installed,
            occupancy: &occupancy,
            now,
            room: None,
        };
        x100_router::hand_off(&world, driver)
    })
}

/// The agent waits for a driver: why, who is told, and a deadline. An agent that was working
/// begins a wait; one already waiting takes the reasons of this try if they differ, and nobody is
/// told again. The deadline is at least the daemon's default wait from now, and that long past
/// the time the work is expected to start, so a queue for a weekly window does not fail its work
/// after a day. A wait on the round's end alone has no deadline and tells nobody, so the first
/// other reason after it is told as a new wait.
pub(crate) fn no_driver(
    state: &ProjectState,
    daemon: &DaemonState,
    clock: &dyn Clock,
    agent: AgentId,
    why: Vec<Incompatible>,
    deadline: std::time::Duration,
) -> Events {
    let Some(a) = state.agent(agent) else {
        return Vec::new();
    };
    let again = match &a.state {
        AgentState::Working => false,
        AgentState::Waiting(Waiting::ForDriver(old)) if *old != why => {
            DriverWait::of(old) != DriverWait::RoundEnd
        }
        _ => return Vec::new(),
    };
    let wait = DriverWait::of(&why);
    let mut out = vec![(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::NoDriver(why.clone()),
        },
    )];
    let set = deadlines(state, agent);
    // The round's end is the daemon's own and its score comes within the eval's time limit, after
    // which the next round lets the agent go on: nobody needs telling, and no deadline is set. One
    // left by an earlier reason of this wait goes too.
    if wait == DriverWait::RoundEnd {
        out.extend(cancelled(&set));
        return out;
    }
    let now = clock.now();
    let due = match wait {
        DriverWait::Queued { expected: Some(at) } => {
            Some(at.max(now) + deadline).filter(|due| set.iter().all(|(_, d)| d < due))
        }
        _ => set.is_empty().then_some(now + deadline),
    };
    if let Some(due) = due {
        out.extend(cancelled(&set));
        out.push((
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id: new_id(clock, JobId::new),
                when: Schedule::Once { at: due },
                does: ProjectJob::Routine(ProjectRoutine::DriverWaitDeadline { agent }),
            }),
        ));
    }
    if again {
        return out;
    }
    let queued = matches!(wait, DriverWait::Queued { .. });
    let parent = state.project().and_then(|p| p.team.parent(agent));
    match parent {
        Some(_) if queued => {}
        Some(parent) => {
            let item = InboxItem::NoDriver {
                agent,
                why: why.clone(),
            };
            let told = state
                .agent(parent)
                .is_some_and(|p| p.items.values().any(|i| *i == item));
            if !told {
                out.push(deliver(clock, parent, item));
            }
        }
        // The CEO answers to the builder, and could not be paid to say so itself.
        None if queued => out.push(notice(
            clock,
            format!(
                "The chief's next turn is queued: {}. It starts by itself when that clears; the \
                 Budget tab shows when.",
                reasons(state, daemon, &why)
            ),
        )),
        None => out.push(notice(
            clock,
            format!(
                "The chief is waiting for a driver: {}.",
                reasons(state, daemon, &why)
            ),
        )),
    }
    out
}

/// The agent has a driver again: its wait for one ends and its deadline is called off.
pub(crate) fn found(state: &ProjectState, agent: AgentId) -> Events {
    let mut out = Vec::new();
    if matches!(
        state.agent(agent).map(|a| &a.state),
        Some(AgentState::Waiting(Waiting::ForDriver(_)))
    ) {
        out.push((
            Actor::Daemon,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::DriverFound,
            },
        ));
    }
    out.extend(cancelled(&deadlines(state, agent)));
    out
}

/// The start of `driver`, and with it the end of its agent's wait for a driver, in one append: a
/// start the log refuses then refuses the end of the wait too, so the agent goes on waiting, with
/// its deadline, as the builder sees it.
pub(crate) fn started(state: &ProjectState, driver: x100_core::driver::Driver) -> Events {
    let mut out = found(state, driver.agent);
    out.push((Actor::Daemon, ProjectEvent::DriverStarted(driver)));
    out
}

fn cancelled(jobs: &[(JobId, x100_core::time::Timestamp)]) -> Events {
    jobs.iter()
        .map(|(job, _)| {
            (
                Actor::Daemon,
                ProjectEvent::Job {
                    job: *job,
                    event: JobEvent::Cancelled { by: Actor::Daemon },
                },
            )
        })
        .collect()
}

/// The deadline jobs of `agent`'s wait for a driver that can still fire, with when each is due.
fn deadlines(state: &ProjectState, agent: AgentId) -> Vec<(JobId, x100_core::time::Timestamp)> {
    state
        .jobs()
        .filter_map(|j| match (&j.job.does, j.state) {
            (
                ProjectJob::Routine(ProjectRoutine::DriverWaitDeadline { agent: of }),
                JobState::Scheduled { due, .. },
            ) if *of == agent => Some((j.job.id, due)),
            _ => None,
        })
        .collect()
}

/// The wait for a driver reached its deadline: every task the agent holds is reported failed to
/// its delegator, and the agent goes idle. What reached it stays unread in its inbox for when a
/// driver is found, and the list of what needs the builder shows it until then; the chief's is
/// the builder's own, who is told so in the chat.
pub(crate) fn deadline_passed(
    state: &ProjectState,
    daemon: &DaemonState,
    clock: &dyn Clock,
    agent: AgentId,
) -> Events {
    let Some(a) = state.agent(agent) else {
        return Vec::new();
    };
    let AgentState::Waiting(Waiting::ForDriver(why)) = &a.state else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for task in &a.open_tasks {
        let summary = format!("No driver could be found: {}.", reasons(state, daemon, why));
        out.extend(report_failed(
            state,
            clock,
            *task,
            TaskFailure::NoDriver(why.clone()),
            summary,
        ));
    }
    let chief = state.project().is_some_and(|p| p.ceo == agent);
    if chief && a.inbox.waiting().next().is_some() {
        out.push(notice(
            clock,
            format!(
                "No driver was found for the chief in time: {}. It has stopped trying, and what \
                 you wrote waits unread in its inbox until a driver is found; the list of what \
                 needs you says what would help.",
                reasons(state, daemon, why)
            ),
        ));
    }
    out.push((
        Actor::Daemon,
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WentIdle,
        },
    ));
    out
}

/// The charge for a turn, and for each budget it takes to its limit, the record and the notice:
/// to the CEO's inbox for a lead, in the chat for the project, since a CEO turn to say so could
/// not be paid for.
pub(crate) fn charged(
    state: &ProjectState,
    clock: &dyn Clock,
    driver: &Driver,
    usage: Usage,
    cost: Money,
    basis: CostBasis,
) -> Events {
    let Some(billed) = x100_router::bill(state, driver, usage, cost, basis) else {
        return Vec::new();
    };
    let mut out = vec![(Actor::Daemon, ProjectEvent::Charged(billed.charge))];
    out.extend(crate::rounds::ended_by_charge(state, cost));
    for reached in billed.reached {
        out.push((Actor::Daemon, ProjectEvent::BudgetReached(reached)));
        match reached {
            BudgetReached::Lead(lead) => {
                if let Some(ceo) = state.project().map(|p| p.ceo) {
                    out.push(deliver(clock, ceo, InboxItem::BudgetReached { lead }));
                }
            }
            BudgetReached::Project => {
                let total = state.project().map_or(Money::ZERO, |p| p.settings.budget);
                out.push(notice(
                    clock,
                    format!(
                        "The project has reached its budget of {}. Nothing new starts until \
                         the budget is raised.",
                        crate::rounds::dollars(total)
                    ),
                ));
            }
            BudgetReached::Lab => {}
        }
    }
    out
}

/// What a harness reported of its account's usage windows: recorded in the daemon's log if it
/// says something new, with a reset job for each window that holds work back. Blocks.
pub(crate) fn usage_heard(
    shared: &Shared,
    harness: HarnessId,
    windows: Vec<UsageWindow>,
    limit: Option<String>,
    backoff: Option<x100_core::capacity::Backoff>,
) {
    let now = shared.clock.now();
    let heard = daemon_commit(&shared.daemon, &shared.daemon_jobs, |d| {
        let Some(account) = d.harness(harness).map(Account::of) else {
            return Vec::new();
        };
        x100_router::heard(d, &account, windows, limit, backoff, now, || {
            new_id(&*shared.clock, JobId::new)
        })
    });
    if let Err(e) = heard {
        eprintln!("x100: a usage report could not be recorded: {e}");
    }
}

/// Reads the daemon's log, decides and appends, under the lock its job clock fires each job
/// under, so no job fires between the read and the append. A writer that calls off a job, as a
/// cool-off or a usage report does the end of the one before, had its whole append refused when
/// that job fired meanwhile, the race the project's writers had (tsk_01M8J21K21AWCJDCW1KP2QWSP6).
/// Wakes the job clock for what it appended. Blocks.
pub(crate) fn daemon_commit(
    daemon: &x100_store::DaemonLog,
    jobs: &x100_jobs::Scheduler<DaemonState>,
    decide: impl FnOnce(&DaemonState) -> Vec<(Actor, DaemonEvent)>,
) -> x100_store::Result<()> {
    daemon_commit_with(daemon, jobs, decide, || {})
}

/// [`daemon_commit`], running `between` after the read and before the append, where the race was.
fn daemon_commit_with(
    daemon: &x100_store::DaemonLog,
    jobs: &x100_jobs::Scheduler<DaemonState>,
    decide: impl FnOnce(&DaemonState) -> Vec<(Actor, DaemonEvent)>,
    between: impl FnOnce(),
) -> x100_store::Result<()> {
    let appended = {
        let _writer = jobs.writer();
        let events = daemon.with_state(decide);
        if events.is_empty() {
            return Ok(());
        }
        between();
        daemon.append_all(events)?
    };
    if !appended.is_empty() {
        jobs.wake();
    }
    Ok(())
}

/// A turn stopped on a usage limit: the window it names is spent until the time it says, or
/// until what the router falls back on. Nothing cools off and nothing retries: the router keeps
/// every harness and model on the account out of new turns until the reset job fires. Returns
/// when the account is spent until, for the failure's record. Blocks.
pub(crate) fn limit_reached(
    shared: &Shared,
    of: HarnessModel,
    said: String,
    resets_at: Option<x100_core::time::Timestamp>,
) -> Option<(
    x100_core::time::Timestamp,
    Option<x100_core::capacity::Backoff>,
)> {
    let now = shared.clock.now();
    let read = x100_drivers::limits::read_limit(&said, now);
    let harness = of.harness;
    let window = shared.daemon.with_state(|d| {
        let account = d.harness(harness).map(Account::of)?;
        let (mut window, backoff) =
            x100_router::spent(d, &account, read.window, resets_at.or(read.resets_at), now);
        // A limit that leaves some models out, as Antigravity's third-party quota leaves its
        // Gemini ones, holds back the account's other models and the one that stopped on it.
        if !read.spares.is_empty() {
            let mut models: std::collections::BTreeSet<_> = d
                .harnesses()
                .filter(|h| Account::of(h) == account)
                .flat_map(|h| h.models.iter().map(|m| m.model.clone()))
                .filter(|m| !read.spares.iter().any(|s| m.0.starts_with(s.as_str())))
                .collect();
            models.insert(of.model);
            window.models = Some(models);
        }
        Some((window, backoff))
    });
    let (window, backoff) = window?;
    let until = window.resets_at;
    usage_heard(shared, harness, vec![window], Some(said), backoff);
    until.map(|at| (at, backoff))
}

/// A turn completed on `harness`: its account's backoff, if it has one, starts again from the
/// shortest hold, since the account answered. Blocks.
pub(crate) fn turn_completed(shared: &Shared, harness: HarnessId) {
    let ended = daemon_commit(&shared.daemon, &shared.daemon_jobs, |d| {
        d.harness(harness)
            .map(Account::of)
            .and_then(|account| x100_router::turn_completed(d, &account))
            .map(|event| (Actor::Daemon, event))
            .into_iter()
            .collect()
    });
    if let Err(e) = ended {
        eprintln!("x100: the end of a backoff could not be recorded: {e}");
    }
}

/// A harness and model failed in a way that looks like the provider's: they cool off for every
/// project, and the daemon's job clock is told of the job that ends it. Blocks.
pub(crate) fn cool_off(shared: &Shared, of: HarnessModel, why: ProviderFailure) {
    let ends = new_id(&*shared.clock, JobId::new);
    let now = shared.clock.now();
    let started = daemon_commit(&shared.daemon, &shared.daemon_jobs, |d| {
        x100_router::cool_off(d, of, why, now, ends)
    });
    if let Err(e) = started {
        eprintln!("x100: a cool-off could not be recorded: {e}");
    }
}

/// A harness failed for a reason only the builder can fix: it is kept out of every project until
/// the builder acts, and every project's loop looks again. Blocks.
pub(crate) fn block(shared: &Shared, harness: HarnessId, why: Blocked) {
    match shared
        .daemon
        .append(Actor::Daemon, DaemonEvent::HarnessBlocked { harness, why })
    {
        Ok(_) => {}
        Err(e) => eprintln!("x100: a blocked harness could not be recorded: {e}"),
    }
}

pub(crate) fn notice(clock: &dyn Clock, body: String) -> (Actor, ProjectEvent) {
    (
        Actor::Daemon,
        ProjectEvent::MessageSent(Message {
            id: new_id(clock, MessageId::new),
            route: Route::DaemonToBuilder,
            body,
            attachments: Vec::new(),
            in_reply_to: None,
        }),
    )
}

/// The builder's pick in the chat, which the chief's turns run on until the builder picks
/// something else or Auto: the model and the effort, each `None` where the router chooses. No
/// other agent has one.
pub(crate) fn turn_override(
    p: &ProjectState,
    agent: AgentId,
) -> (
    Option<x100_core::harness::ModelName>,
    Option<x100_core::effort::Effort>,
) {
    if p.project().is_some_and(|proj| proj.ceo == agent) {
        return x100_router::chat_pick(p);
    }
    (None, None)
}

/// Why no driver fits, in words for the builder, each harness by its name as the list names it.
fn reasons(state: &ProjectState, daemon: &DaemonState, why: &[Incompatible]) -> String {
    let harness = |h: HarnessId| {
        daemon
            .harness(h)
            .map_or("an unknown harness", |h| h.kind.name())
    };
    let words: Vec<String> = why
        .iter()
        .map(|w| match w {
            Incompatible::NoEffortInRange => {
                "nothing offered runs at an effort inside its range that meets its task".into()
            }
            Incompatible::NothingAllowed => "what would fit is not allowed in this project".into(),
            Incompatible::HarnessBlocked(h) => format!(
                "{} cannot be used until the builder acts on it, as the list of what needs the \
                 builder says",
                harness(*h)
            ),
            Incompatible::CoolingOff(of) => format!(
                "{} on {} is cooling off after a provider failure",
                of.model.0,
                harness(of.harness)
            ),
            Incompatible::MachineFull { .. } => "the machine is at its cap of drivers".into(),
            Incompatible::LoginFull { login } => format!(
                "the login at {} has as many terminal drivers as the daemon allows",
                login.0
            ),
            Incompatible::Budget(BudgetReached::Project) => {
                "the project has reached its budget".into()
            }
            Incompatible::Budget(BudgetReached::Lead(lead)) => format!(
                "{} has reached its budget",
                who(state, x100_core::party::Party::Agent(*lead))
            ),
            Incompatible::Budget(BudgetReached::Lab) => "the lab has reached its cap".into(),
            Incompatible::Allowance {
                account,
                window,
                used,
                stops_at,
                ..
            } => {
                let whose = match account {
                    Account::Login(login) => format!("the login at {}", login.0),
                    Account::Harness(h) => format!("the account of {}", harness(*h)),
                };
                if *used >= Percent::ALL {
                    format!("{whose} has used up its {window} window")
                } else {
                    format!(
                        "{whose} has used {}% of its {window} window, and this work starts only \
                         below {}%",
                        used.value(),
                        stops_at.value()
                    )
                }
            }
            Incompatible::MemoryLow { free, floor } => {
                format!("the machine has {free} of memory free, below its floor of {floor}")
            }
            Incompatible::DiskLow { free, floor } => {
                format!("the disk has {free} free, below its floor of {floor}")
            }
            Incompatible::BuildRoom {
                free,
                needed,
                builds,
            } => format!(
                "the disk has {free} free, below the {needed} that the floor and room for \
                 {builds} builds of this project need"
            ),
            Incompatible::RoundOver(round) => format!(
                "round {round} of the objective is over, and work resumes when its score is in"
            ),
        })
        .collect();
    words.join("; ")
}

#[cfg(test)]
mod tests {
    use x100_core::agent::AgentState;
    use x100_core::event::Seq;
    use x100_core::fold::ProjectState;
    use x100_core::objective::RoundNo;
    use x100_core::testing::fernleaf;
    use x100_core::time::{FakeClock, Timestamp};

    use super::*;

    /// An agent of Fernleaf's that is working and has a parent to tell.
    fn working() -> (ProjectState, AgentId) {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).unwrap();
        let agent = state
            .agents()
            .find(|a| {
                a.state == AgentState::Working
                    && state.project().unwrap().team.parent(a.id).is_some()
            })
            .map(|a| a.id)
            .expect("Fernleaf has a working agent under another");
        (state, agent)
    }

    fn told_or_deadline(events: &Events) -> (bool, bool) {
        let told = events.iter().any(|(_, e)| {
            matches!(
                e,
                ProjectEvent::Agent {
                    event: AgentEvent::Delivered {
                        what: InboxItem::NoDriver { .. },
                        ..
                    },
                    ..
                }
            )
        });
        let deadline = events
            .iter()
            .any(|(_, e)| matches!(e, ProjectEvent::JobScheduled(_)));
        (told, deadline)
    }

    /// tsk_01M8M15ZGX03ETJM0P8Q6FGCE1: a second failure while a harness cools off restarts the
    /// cool-off and calls off the old end, which the daemon's job clock fires meanwhile, from
    /// another thread. Unlocked, the job fired between the writer's read and its append, and the
    /// whole append was refused ("Job in state Done does not accept Cancelled"). Under the daemon
    /// writer the job clock waits for the append, and then finds the old end called off.
    #[test]
    fn a_daemon_writer_that_calls_off_a_job_is_not_refused_by_the_job_firing_meanwhile() {
        use std::sync::Arc;
        use x100_core::testing::{START, daemon_log, gpt, opus, sonnet};
        let dir = tempfile::tempdir().unwrap();
        let clock = FakeClock::new(START);
        let shared_clock: Arc<dyn x100_core::time::Clock> = Arc::new(clock.clone());
        let daemon = x100_store::open_daemon_log(dir.path(), Arc::clone(&shared_clock)).unwrap();
        for e in daemon_log(START) {
            daemon.append(e.by, e.event).unwrap();
        }
        let jobs = x100_jobs::Scheduler::new(daemon.clone(), Arc::clone(&shared_clock));
        let (of, old_end) = daemon
            .with_state(|d| {
                [opus(), sonnet(), gpt()]
                    .into_iter()
                    .find_map(|of| d.cooling_off(&of).map(|c| (of.clone(), c.ends)))
            })
            .expect("a cool-off in force");
        let due = daemon.with_state(|d| d.cooling_off(&of).unwrap().cool_off.until);
        clock.set(due).unwrap();
        let fired = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (pass, done) = std::sync::mpsc::channel();
        let decide = |d: &DaemonState| {
            x100_router::cool_off(
                d,
                of.clone(),
                ProviderFailure::RateLimited { retry_after: None },
                due,
                JobId::from_u128(0xc0),
            )
        };
        // Between the read and the append, the job clock's pass, from its own thread. It is over
        // at once unless the writer holds it back.
        let between = || {
            let (jobs, fired, pass) = (jobs.clone(), Arc::clone(&fired), pass.clone());
            std::thread::spawn(move || {
                jobs.fire_due(|f| fired.lock().unwrap().push(f.job.id))
                    .unwrap();
                let _ = pass.send(());
            });
            let _ = done.recv_timeout(std::time::Duration::from_secs(2));
        };
        let restarted = daemon_commit_with(&daemon, &jobs, decide, between);
        assert!(restarted.is_ok(), "the restart is recorded: {restarted:?}");
        // The pass held back goes on now, and finds the old end called off.
        let _ = done.recv_timeout(std::time::Duration::from_secs(60));
        let old = daemon.with_state(|d| d.jobs().find(|j| j.job.id == old_end).map(|j| j.state));
        assert_eq!(old, Some(JobState::Cancelled));
        assert!(!fired.lock().unwrap().contains(&old_end));
    }

    /// `events` as the store appends them: all, or none if the fold refuses one.
    fn appended(state: &ProjectState, events: &Events) -> Result<ProjectState, ()> {
        let mut next = state.clone();
        for (by, event) in events {
            let e = x100_core::event::Envelope {
                seq: Seq(next.seq().map_or(1, |s| s.0 + 1)),
                at: Timestamp::from_millis(2),
                by: *by,
                event: event.clone(),
            };
            next.admit(&e).map_err(drop)?;
            next.apply(&e).map_err(drop)?;
        }
        Ok(next)
    }

    /// tsk_01M8JRAKEYP74HZM6WKJ7KB25K: the end of a wait for a driver was written before the
    /// driver's start, which the log then refused, so the agent read as working with no driver,
    /// its deadline called off, and nothing brought it a turn. Written with the start, a refused
    /// start leaves the agent waiting with its deadline; one that goes in ends the wait.
    #[test]
    fn a_refused_start_leaves_the_agent_waiting_for_a_driver_with_its_deadline() {
        let (state, agent) = working();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let full = vec![Incompatible::LoginFull {
            login: x100_core::harness::Login("/home/builder/.claude".into()),
        }];
        // Its driver failed, so the next turn needs a new one.
        let failed: Events = state
            .acting_drivers(agent)
            .into_iter()
            .map(|driver| {
                let event =
                    x100_core::driver::DriverEvent::Failed(x100_core::driver::Failure::StreamBroke);
                (Actor::Daemon, ProjectEvent::Driver { driver, event })
            })
            .collect();
        let state = appended(&state, &failed).unwrap();
        let queued = no_driver(
            &state,
            &DaemonState::default(),
            &clock,
            agent,
            full,
            std::time::Duration::from_secs(3600),
        );
        let waiting = appended(&state, &queued).unwrap();
        let deadline = || deadlines(&waiting, agent);
        assert_eq!(deadline().len(), 1, "the wait has its deadline");
        let range = waiting.project().unwrap().team.effort(agent).unwrap();
        let record = |effort| x100_core::driver::Driver {
            id: x100_core::id::DriverId::from_u128(0xd0),
            agent,
            harness: x100_core::id::HarnessId::from_u128(1),
            model: x100_core::harness::ModelName("m".into()),
            effort,
            machine: x100_core::id::MachineId::from_u128(1),
            purpose: x100_core::driver::Purpose::Work,
            view: x100_core::driver::View::Headless,
            why: x100_core::driver::StartReason::Wake,
            chosen: Default::default(),
            task: None,
        };
        let outside = x100_core::effort::Effort::ALL
            .into_iter()
            .find(|e| !range.contains(*e))
            .expect("a range narrower than every effort");
        assert!(
            appended(&waiting, &started(&waiting, record(outside))).is_err(),
            "the log refuses the start, and the wait's end with it"
        );
        let started = appended(&waiting, &started(&waiting, record(range.min()))).unwrap();
        assert_eq!(started.agent(agent).unwrap().state, AgentState::Working);
        assert!(deadlines(&started, agent).is_empty(), "its deadline is off");
    }

    #[test]
    fn a_wait_on_the_rounds_end_alone_tells_nobody_and_has_no_deadline() {
        let (state, agent) = working();
        let clock = FakeClock::new(Timestamp::from_millis(1));
        let wait = std::time::Duration::from_secs(60);
        let round = vec![Incompatible::RoundOver(RoundNo(1))];
        assert_eq!(
            told_or_deadline(&no_driver(
                &state,
                &DaemonState::default(),
                &clock,
                agent,
                round,
                wait
            )),
            (false, false)
        );
        // Anything else, no reason at all included, is told to the parent with a deadline.
        for why in [vec![], vec![Incompatible::NothingAllowed]] {
            assert_eq!(
                told_or_deadline(&no_driver(
                    &state,
                    &DaemonState::default(),
                    &clock,
                    agent,
                    why.clone(),
                    wait
                )),
                (true, true),
                "{why:?}"
            );
        }
    }

    /// Applies `events` after what `state` holds, as the daemon's, at the clock's time.
    fn then(state: &mut ProjectState, clock: &FakeClock, events: Events) {
        for (by, event) in events {
            let seq = Seq(state.seq().map_or(1, |s| s.0 + 1));
            let at = clock.now();
            state
                .apply(&x100_core::event::Envelope { seq, at, by, event })
                .expect("the log folds");
        }
    }

    fn window_spent_until(at: Timestamp) -> Incompatible {
        Incompatible::Allowance {
            account: Account::Login(x100_core::harness::Login("builder@example.com".into())),
            window: "five-hour".into(),
            used: Percent::ALL,
            stops_at: Percent::ALL,
            resets_at: Some(at),
        }
    }

    fn deadlines_due(state: &ProjectState, agent: AgentId) -> Vec<Timestamp> {
        deadlines(state, agent)
            .into_iter()
            .map(|(_, d)| d)
            .collect()
    }

    #[test]
    fn a_queued_agent_whose_reasons_become_the_rounds_end_alone_loses_its_deadline_and_tells_nobody()
     {
        let (mut state, agent) = working();
        let clock = FakeClock::new(Timestamp::from_millis(1_000_000));
        let wait = std::time::Duration::from_secs(60);
        let reset = clock.now() + std::time::Duration::from_secs(3_600);
        // A spent window, with the round over too for drivers past it: queued, with the window's
        // deadline, and the parent not woken.
        let queued = vec![
            window_spent_until(reset),
            Incompatible::RoundOver(RoundNo(1)),
        ];
        let events = no_driver(&state, &DaemonState::default(), &clock, agent, queued, wait);
        assert_eq!(told_or_deadline(&events), (false, true));
        then(&mut state, &clock, events);
        assert_eq!(deadlines_due(&state, agent), [reset + wait]);
        // The window resets before the round's score is in: only the round holds the agent now.
        clock.advance(std::time::Duration::from_secs(3_700));
        let round = vec![Incompatible::RoundOver(RoundNo(1))];
        let events = no_driver(
            &state,
            &DaemonState::default(),
            &clock,
            agent,
            round.clone(),
            wait,
        );
        assert_eq!(told_or_deadline(&events), (false, false));
        then(&mut state, &clock, events);
        assert_eq!(deadlines_due(&state, agent), []);
        assert_eq!(
            state.agent(agent).unwrap().state,
            AgentState::Waiting(Waiting::ForDriver(round))
        );
    }

    /// Work paid from a lead's spent budget, on a harness that is cooling off too, waits on the
    /// budget, which only the chief or the builder raises: the agent's parent is told, as for the
    /// budget alone. The cool-off alone is queued work that clears by itself, and nobody is told.
    #[test]
    fn work_out_of_its_leads_budget_whose_harness_is_also_cooling_off_is_told_to_its_parent() {
        let (state, agent) = working();
        let team = &state.project().unwrap().team;
        let parent = team.parent(agent).expect("it has a parent");
        let mut lead = agent;
        while team.parent(lead) != Some(state.project().unwrap().ceo) {
            lead = team.parent(lead).expect("under the chief");
        }
        let clock = FakeClock::new(Timestamp::from_millis(1_000_000));
        let wait = std::time::Duration::from_secs(60);
        let cooling = Incompatible::CoolingOff(x100_core::harness::HarnessModel {
            harness: x100_core::id::HarnessId::from_u128(1),
            model: x100_core::harness::ModelName("m".into()),
        });
        let budget = Incompatible::Budget(BudgetReached::Lead(lead));
        let told_to = |events: &Events| -> Vec<AgentId> {
            events
                .iter()
                .filter_map(|(_, e)| match e {
                    ProjectEvent::Agent {
                        agent,
                        event:
                            AgentEvent::Delivered {
                                what: InboxItem::NoDriver { .. },
                                ..
                            },
                    } => Some(*agent),
                    _ => None,
                })
                .collect()
        };
        let daemon = DaemonState::default();
        for why in [
            vec![budget.clone(), cooling.clone()],
            vec![cooling.clone(), budget.clone()],
            vec![budget.clone()],
        ] {
            let events = no_driver(&state, &daemon, &clock, agent, why.clone(), wait);
            assert_eq!(told_to(&events), [parent], "{why:?}");
        }
        let events = no_driver(&state, &daemon, &clock, agent, vec![cooling], wait);
        assert_eq!(told_to(&events), [], "a cool-off alone clears by itself");
    }

    #[test]
    fn a_reason_after_a_wait_on_the_rounds_end_alone_is_told_as_a_new_wait() {
        let (mut state, agent) = working();
        let clock = FakeClock::new(Timestamp::from_millis(1_000_000));
        let wait = std::time::Duration::from_secs(60);
        let events = no_driver(
            &state,
            &DaemonState::default(),
            &clock,
            agent,
            vec![Incompatible::RoundOver(RoundNo(1))],
            wait,
        );
        then(&mut state, &clock, events);
        // The next round opens, and the project's budget now refuses the agent: its parent hears
        // of it, and the wait has a deadline, as for any first refusal of that kind.
        clock.advance(std::time::Duration::from_secs(10));
        let budget = vec![Incompatible::Budget(BudgetReached::Project)];
        let events = no_driver(&state, &DaemonState::default(), &clock, agent, budget, wait);
        assert_eq!(told_or_deadline(&events), (true, true));
        then(&mut state, &clock, events);
        assert_eq!(deadlines_due(&state, agent), [clock.now() + wait]);
        // A window spent after the round's wait queues the agent as a first refusal does.
        let (mut state, agent) = working();
        let events = no_driver(
            &state,
            &DaemonState::default(),
            &clock,
            agent,
            vec![Incompatible::RoundOver(RoundNo(1))],
            wait,
        );
        then(&mut state, &clock, events);
        let reset = clock.now() + std::time::Duration::from_secs(3_600);
        let events = no_driver(
            &state,
            &DaemonState::default(),
            &clock,
            agent,
            vec![window_spent_until(reset)],
            wait,
        );
        assert_eq!(told_or_deadline(&events), (false, true));
        then(&mut state, &clock, events);
        assert_eq!(deadlines_due(&state, agent), [reset + wait]);
    }
}
