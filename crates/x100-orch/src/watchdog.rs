//! The watchdog (PRD-111 part D, ADD-33 item 6): nothing in a project sits stuck silently. It
//! sweeps for work that has been stuck past the daemon's thresholds and nudges the manager who
//! can act on it, with one [`InboxItem::Stuck`] that lists everything stuck under it, most urgent
//! first and then the oldest.
//!
//! - A task in review that its delegator has not reviewed: its report is failed, or nothing under
//!   it is still going (`stuck_review_after`).
//! - Tasks waiting in a worker's queue behind a worker that is full, stopped or not finishing
//!   (`stuck_queue_after`). A queued task a free slot could take is promoted at the tick instead.
//! - An agent waiting for a driver, counted from when it was expected to start, or held after
//!   its drivers kept failing (`stuck_driver_after`).
//!
//! A manager is told again about the same set only after `stuck_renudge_after`. Anything new in
//! it is told once the set has settled, [`SETTLE`] after the last nudge, so work found stuck one
//! piece at a time is one nudge; and no nudge is added while the last still waits unread in the
//! manager's inbox. What a manager was last told is in the log, as the delivery of the item,
//! so a restart neither forgets it nor tells everyone again. The builder is no one's manager here:
//! the chief's own waits and reports to the builder are on the builder's list instead.
//!
//! One job, [`ProjectRoutine::Watchdog`], fires when the next piece of work would become stuck or
//! be told again, and no sooner. [`armed`] keeps it so after every append; a paused project, and
//! one where nothing could become stuck, has none scheduled.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::Priority;
use x100_core::comment::Said;
use x100_core::driver::DriverWait;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::{Actor, Party};
use x100_core::settings::DaemonSettings;
use x100_core::stuck::StuckWork;
use x100_core::task::{Outcome, ReviewState, TaskState};
use x100_core::time::{Clock, Timestamp};

use crate::ctx::Events;
use crate::ids::new_id;
use crate::settle::deliver;
use crate::tools::promoted;

/// How long a task may stay Open, with nobody assigned, before the chief is nudged to triage it.
/// **Proposed by the builder, 2026-12-01.**
pub(crate) const OPEN_TOO_LONG: Duration = Duration::from_secs(24 * 60 * 60);

/// How long after a nudge new stuck work waits to be told, so work found stuck one piece at a time
/// reaches its manager as one nudge rather than one each.
const SETTLE: Duration = Duration::from_secs(10 * 60);

/// How long work may sit before it is stuck, and how long before the same set is told again.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    review: Duration,
    queue: Duration,
    driver: Duration,
    again: Duration,
}

impl Limits {
    pub fn of(s: &DaemonSettings) -> Self {
        Self {
            review: s.stuck_review_after,
            queue: s.stuck_queue_after,
            driver: s.stuck_driver_after,
            again: s.stuck_renudge_after,
        }
    }
}

/// One piece of work that is stuck, or will be at `due` if nothing changes.
struct Candidate {
    manager: AgentId,
    work: StuckWork,
    due: Timestamp,
    priority: Priority,
    /// The log's order of the task it concerns, so ties sort as the tasks were opened.
    seq: usize,
}

/// What a sweep at `now` finds: each manager to nudge now, with its work in the order told, and
/// when the next sweep could find something, if anything could become stuck.
pub(crate) struct Sweep {
    pub nudges: Vec<(AgentId, Vec<StuckWork>)>,
    pub next: Option<Timestamp>,
}

pub(crate) fn sweep(state: &ProjectState, now: Timestamp, limits: Limits) -> Sweep {
    let mut by_manager: BTreeMap<AgentId, Vec<Candidate>> = BTreeMap::new();
    if !state.is_paused() {
        for c in candidates(state, limits) {
            by_manager.entry(c.manager).or_default().push(c);
        }
    }
    let mut nudges = Vec::new();
    let mut next: Option<Timestamp> = None;
    let mut soonest = |at: Timestamp| next = Some(next.map_or(at, |n| n.min(at)));
    for (manager, mut all) in by_manager {
        all.sort_by_key(|c| (Reverse(c.priority), c.work.since(), c.seq));
        let (stuck, coming): (Vec<_>, Vec<_>) = all.into_iter().partition(|c| c.due <= now);
        for c in &coming {
            soonest(c.due);
        }
        if stuck.is_empty() {
            continue;
        }
        let keys: BTreeSet<_> = stuck.iter().map(|c| c.work.key()).collect();
        let told = state.stuck_told(manager);
        let again_at = told.map(|t| t.at + limits.again);
        let settled_at = told.map(|t| t.at + SETTLE);
        // Work found stuck one piece at a time, as a manager's own clean-up does, is told in one
        // nudge once the set has settled, and none is added while the last still waits unread.
        let unread = state.agent(manager).is_some_and(|a| {
            a.items
                .values()
                .any(|i| matches!(i, InboxItem::Stuck { .. }))
        });
        let tell = !unread
            && match (told, again_at, settled_at) {
                (Some(t), Some(again), Some(settled)) => {
                    (!keys.is_subset(&t.keys) && now >= settled) || now >= again
                }
                _ => true,
            };
        if tell {
            nudges.push((manager, stuck.into_iter().map(|c| c.work).collect()));
            soonest(now + limits.again);
        } else {
            let grew = told.is_some_and(|t| !keys.is_subset(&t.keys));
            match (grew, settled_at, again_at) {
                (true, Some(settled), _) if settled > now => soonest(settled),
                (_, _, Some(again)) => soonest(again.max(now + SETTLE)),
                _ => soonest(now + SETTLE),
            }
        }
    }
    Sweep { nudges, next }
}

/// Every piece of work that is stuck or could become so, each with the manager to tell.
fn candidates(state: &ProjectState, limits: Limits) -> Vec<Candidate> {
    let Some(team) = state.project().map(|p| &p.team) else {
        return Vec::new();
    };
    let manager = |agent: AgentId| {
        team.parent(agent)
            .filter(|m| !team.is_retired(*m) && !team.is_retired(agent))
    };
    let mut out = Vec::new();
    for t in state.tasks() {
        let TaskState::InReview(a, report, ReviewState::Requested) = &t.state else {
            continue;
        };
        let Party::Agent(delegator) = a.delegator else {
            continue;
        };
        // A reflection's failed report closes it at once, and a task the builder stopped is the
        // builder's to start again.
        if state.reflection_of(t.task.id).is_some()
            || state.stop_covering(t.task.id).is_some()
            || team.is_retired(delegator)
        {
            continue;
        }
        let failed = matches!(report.outcome, Outcome::Failed(_));
        if !failed && going_under(state, t.task.id) {
            continue;
        }
        let since = t
            .thread
            .iter()
            .rev()
            .find(|e| matches!(e.said, Said::Report { .. }))
            .map_or(t.opened, |e| e.at);
        out.push(Candidate {
            manager: delegator,
            work: StuckWork::Review {
                task: t.task.id,
                failed,
                since,
            },
            due: since + limits.review,
            priority: t.priority,
            seq: t.seq,
        });
    }
    // Open work nobody was given, for the chief to triage, as one batch.
    let ceo = state.project().map(|p| p.ceo);
    let open: Vec<_> = state
        .tasks()
        .filter(|t| matches!(t.state, TaskState::Open))
        .filter(|t| state.reflection_of(t.task.id).is_none())
        .collect();
    if let (Some(ceo), Some(oldest)) = (ceo, open.iter().min_by_key(|t| (t.opened, t.seq))) {
        out.push(Candidate {
            manager: ceo,
            work: StuckWork::Open {
                tasks: open.iter().map(|t| t.task.id).collect(),
                since: oldest.opened,
            },
            due: oldest.opened + OPEN_TOO_LONG,
            priority: open
                .iter()
                .map(|t| t.priority)
                .max()
                .unwrap_or(Priority::Normal),
            seq: oldest.seq,
        });
    }
    // An assignee gone from its work is raised to the task's reviewer, who reassigns it.
    for t in state.tasks() {
        let Some(a) = t.state.assignment().filter(|_| !t.state.is_finished()) else {
            continue;
        };
        let Party::Agent(reviewer) = a.reviewer() else {
            continue;
        };
        if team.is_retired(reviewer) || t.state.approved() {
            continue;
        }
        let gone = if team.is_retired(a.assignee) {
            Some((true, t.queued.map_or(t.opened, |q| q.at)))
        } else {
            state.stop_holding(a.assignee).map(|s| (false, s.at))
        };
        if let Some((retired, since)) = gone {
            out.push(Candidate {
                manager: reviewer,
                work: StuckWork::Gone {
                    task: t.task.id,
                    agent: a.assignee,
                    retired,
                    since,
                },
                due: since,
                priority: t.priority,
                seq: t.seq,
            });
        }
    }
    // What a free slot takes now is promoted at the tick, not told.
    let promoting: BTreeSet<TaskId> = state.promotions().into_iter().map(|(t, _)| t).collect();
    for a in state.agents() {
        let Some(m) = manager(a.id) else {
            continue;
        };
        let queue: Vec<_> = state
            .queue(a.id)
            .into_iter()
            .filter(|t| !promoting.contains(t))
            .filter_map(|t| state.task(t))
            // One x100 started the worker on is the worker's own work, not waiting for it.
            .filter(|t| t.scheduled != Some(a.id))
            .collect();
        if let Some(head) = queue.first() {
            let since = queue
                .iter()
                .map(|t| t.queued.map_or(t.opened, |q| q.at))
                .min()
                .unwrap_or(head.opened);
            out.push(Candidate {
                manager: m,
                work: StuckWork::Queue {
                    worker: a.id,
                    tasks: queue.iter().map(|t| t.task.id).collect(),
                    since,
                },
                due: since + limits.queue,
                priority: head.priority,
                seq: head.seq,
            });
        }
        // The builder's stop holds an agent on purpose.
        if state.stop_holding(a.id).is_some() {
            continue;
        }
        let waiting = match &a.state {
            AgentState::Waiting(Waiting::ForDriver(why)) => {
                // The round's end is the daemon's own, and its score comes within the eval's time.
                let wait = DriverWait::of(why);
                let since = state.driver_wait_since(a.id);
                match (wait, since) {
                    (DriverWait::RoundEnd, _) | (_, None) => None,
                    (DriverWait::Queued { expected: Some(at) }, Some(since)) => {
                        Some((since, since.max(at), false))
                    }
                    (_, Some(since)) => Some((since, since, false)),
                }
            }
            _ => state.held_since(a.id).map(|since| (since, since, true)),
        };
        if let Some((since, from, held)) = waiting {
            let (priority, seq) = a
                .open_tasks
                .iter()
                .filter_map(|t| state.task(*t))
                .map(|t| (t.priority, Reverse(t.seq)))
                .max()
                .map_or((Priority::Normal, usize::MAX), |(p, Reverse(s))| (p, s));
            out.push(Candidate {
                manager: m,
                work: StuckWork::Driver {
                    agent: a.id,
                    held,
                    since,
                },
                due: from + limits.driver,
                priority,
                seq,
            });
        }
    }
    out
}

/// Whether work under `task` is still going: a task below it queued, in progress or in review.
fn going_under(state: &ProjectState, task: TaskId) -> bool {
    let mut below: Vec<TaskId> = state
        .task(task)
        .map(|t| t.children.clone())
        .unwrap_or_default();
    while let Some(t) = below.pop() {
        let Some(r) = state.task(t) else {
            continue;
        };
        if matches!(
            r.state,
            TaskState::Pending(_) | TaskState::InProgress(_) | TaskState::InReview(..)
        ) {
            return true;
        }
        below.extend(r.children.iter().copied());
    }
    false
}

/// The watchdog's job fired: whatever a free slot can take is promoted, each manager with stuck
/// work it has not been told of within the window is told, and the next tick is scheduled.
pub(crate) fn tick(state: &ProjectState, clock: &dyn Clock, limits: Limits) -> Events {
    if state.is_paused() {
        return Vec::new();
    }
    let now = clock.now();
    let mut out = promoted(state, clock);
    let found = sweep(state, now, limits);
    for (manager, work) in found.nudges {
        out.push(deliver(clock, manager, InboxItem::Stuck { at: now, work }));
    }
    if let Some(at) = found.next {
        out.push(scheduled(clock, at));
    }
    out
}

/// The events that leave one watchdog job scheduled, due when the next sweep could find
/// something, or none in a paused project or one where nothing could become stuck. A job due
/// sooner than that is kept: it finds nothing and schedules the next.
pub(crate) fn armed(state: &ProjectState, clock: &dyn Clock, limits: Limits) -> Events {
    let now = clock.now();
    let found = sweep(state, now, limits);
    let want = if found.nudges.is_empty() {
        found.next
    } else {
        Some(now)
    };
    let mut jobs: Vec<(Timestamp, JobId)> = state
        .jobs()
        .filter_map(|j| match (&j.job.does, j.state) {
            (ProjectJob::Routine(ProjectRoutine::Watchdog), JobState::Scheduled { due, .. }) => {
                Some((due, j.job.id))
            }
            _ => None,
        })
        .collect();
    jobs.sort();
    let keep = match (want, jobs.first()) {
        (Some(want), Some((due, job))) if *due <= want => Some(*job),
        _ => None,
    };
    let mut out: Events = jobs
        .iter()
        .filter(|(_, job)| Some(*job) != keep)
        .map(|(_, job)| {
            (
                Actor::Daemon,
                ProjectEvent::Job {
                    job: *job,
                    event: JobEvent::Cancelled { by: Actor::Daemon },
                },
            )
        })
        .collect();
    if let (Some(want), None) = (want, keep) {
        out.push(scheduled(clock, want));
    }
    out
}

fn scheduled(clock: &dyn Clock, at: Timestamp) -> (Actor, ProjectEvent) {
    (
        Actor::Daemon,
        ProjectEvent::JobScheduled(Job {
            id: new_id(clock, JobId::new),
            when: Schedule::Once { at },
            does: ProjectJob::Routine(ProjectRoutine::Watchdog),
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use x100_core::agent::AgentEvent;
    use x100_core::capacity::Account;
    use x100_core::driver::Incompatible;
    use x100_core::event::ProjectEvent;
    use x100_core::harness::Login;
    use x100_core::id::MachineId;
    use x100_core::money::Percent;
    use x100_core::party::Actor;
    use x100_core::stuck::StuckWork;
    use x100_core::testing::{LogBuilder, fernleaf};

    use super::{Limits, Sweep, sweep};

    const HOUR: Duration = Duration::from_secs(3600);
    const MINUTE: Duration = Duration::from_secs(60);

    fn limits() -> Limits {
        Limits {
            review: 100 * HOUR,
            queue: 100 * HOUR,
            driver: HOUR,
            again: 4 * HOUR,
        }
    }

    /// The driver waits a sweep finds, by manager.
    fn drivers(found: &Sweep) -> Vec<(x100_core::id::AgentId, StuckWork)> {
        found
            .nudges
            .iter()
            .flat_map(|(m, work)| {
                work.iter()
                    .filter(|w| matches!(w, StuckWork::Driver { .. }))
                    .map(|w| (*m, w.clone()))
            })
            .collect()
    }

    /// Backend waits for a driver on `why` from now; returns since when.
    fn waits(b: &mut LogBuilder, agent: x100_core::id::AgentId, why: Vec<Incompatible>) {
        b.push(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::NoDriver(why),
            },
        );
    }

    /// Tells `manager` of everything a sweep at `at` finds for it, as the tick does.
    fn told(b: &mut LogBuilder, manager: x100_core::id::AgentId, at: x100_core::time::Timestamp) {
        let found = sweep(b.state(), at, limits());
        let (_, work) = found
            .nudges
            .into_iter()
            .find(|(m, _)| *m == manager)
            .expect("a nudge for the manager");
        b.deliver(manager, x100_core::inbox::InboxItem::Stuck { at, work });
    }

    /// Work found stuck one piece at a time is told as one nudge once the set has settled, not one
    /// nudge each: during a manager's clean-up, Tech was told 1, 2, 3 and 4 pieces within three
    /// seconds.
    #[test]
    fn new_stuck_work_waits_for_the_set_to_settle_and_an_unread_nudge() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let full = Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        };
        let manager = b.state().project().unwrap().team.parent(f.backend).unwrap();
        let other = b
            .state()
            .project()
            .unwrap()
            .team
            .children(manager)
            .find(|a| *a != f.backend)
            .expect("a second agent under the manager");
        // Backend waits for a driver from now, and the other agent five minutes later.
        waits(&mut b, f.backend, vec![full.clone()]);
        b.advance(5 * MINUTE);
        b.deliver(other, x100_core::inbox::InboxItem::Task { task: f.api });
        waits(&mut b, other, vec![full]);
        // An hour after Backend began, the manager is told of Backend alone, and reads it.
        b.advance(HOUR - 5 * MINUTE);
        let first = b.now();
        told(&mut b, manager, first);
        let live = b
            .state()
            .live_drivers()
            .find(|d| d.driver.agent == manager)
            .map(|d| d.driver.id);
        let d = live.unwrap_or_else(|| {
            let backend = b.state().driver(f.backend_driver).unwrap().driver.clone();
            let on = x100_core::harness::HarnessModel {
                harness: backend.harness,
                model: backend.model,
            };
            let effort = b
                .state()
                .project()
                .unwrap()
                .team
                .effort(manager)
                .unwrap()
                .min();
            b.start_driver(manager, on, effort, x100_core::driver::StartReason::Wake)
        });
        b.turn(d, 1_000, |_| {});
        // The other agent is stuck five minutes later, inside the settle window: not told yet.
        let settles = b.state().stuck_told(manager).unwrap().at + super::SETTLE;
        let soon = sweep(b.state(), first + 5 * MINUTE, limits());
        assert!(
            soon.nudges.is_empty(),
            "told again within the settle window"
        );
        assert_eq!(
            soon.next,
            Some(settles),
            "looked at again once the set settles"
        );
        // Once the set has settled, both are told in one nudge.
        let settled = sweep(b.state(), settles, limits());
        assert_eq!(drivers(&settled).len(), 2, "both told in one nudge");
        // An unread nudge holds back the next, even past the window for telling again.
        b.advance(super::SETTLE);
        told(&mut b, manager, settles);
        assert!(
            sweep(b.state(), first + 10 * HOUR, limits())
                .nudges
                .is_empty()
        );
    }

    #[test]
    fn a_wait_for_a_driver_is_stuck_past_the_threshold_and_told_to_the_agents_manager() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let full = Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        };
        waits(&mut b, f.backend, vec![full]);
        let since = b.now();
        let manager = b.state().project().unwrap().team.parent(f.backend).unwrap();
        let before = sweep(b.state(), since + HOUR - Duration::from_secs(1), limits());
        assert!(drivers(&before).is_empty());
        assert!(before.next.is_some_and(|n| n <= since + HOUR));
        let at = sweep(b.state(), since + HOUR, limits());
        assert_eq!(
            drivers(&at),
            [(
                manager,
                StuckWork::Driver {
                    agent: f.backend,
                    held: false,
                    since
                }
            )]
        );
    }

    /// A queue for a usage window counts from the window's reset, so a long known wait is not
    /// stuck until it runs past it.
    #[test]
    fn a_wait_for_a_window_counts_from_when_it_was_expected_to_start() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let resets = b.now() + 30 * HOUR;
        let window = Incompatible::Allowance {
            account: Account::Login(Login("/home/builder/.claude".into())),
            window: "weekly".into(),
            used: Percent::new(100).unwrap(),
            stops_at: Percent::new(90).unwrap(),
            resets_at: Some(resets),
        };
        waits(&mut b, f.backend, vec![window]);
        let since = b.now();
        assert!(drivers(&sweep(b.state(), since + 2 * HOUR, limits())).is_empty());
        assert!(
            drivers(&sweep(
                b.state(),
                resets + HOUR - Duration::from_secs(1),
                limits()
            ))
            .is_empty()
        );
        assert_eq!(
            drivers(&sweep(b.state(), resets + HOUR, limits()))
                .into_iter()
                .map(|(_, w)| w)
                .collect::<Vec<_>>(),
            [StuckWork::Driver {
                agent: f.backend,
                held: false,
                since
            }]
        );
    }

    /// The round's end is the daemon's own and is never told.
    #[test]
    fn a_wait_on_the_rounds_end_is_never_stuck() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        waits(
            &mut b,
            f.backend,
            vec![Incompatible::RoundOver(x100_core::objective::RoundNo(1))],
        );
        assert!(drivers(&sweep(b.state(), b.now() + 100 * HOUR, limits())).is_empty());
    }

    /// The nudge in an agent's words: the queue's depth, how long it has waited, and its order.
    #[test]
    fn the_nudge_says_how_deep_the_queue_is_how_long_it_waited_and_its_order() {
        use x100_core::inbox::InboxItem;
        let f = fernleaf();
        let b = LogBuilder::after(f.log.clone());
        let since = b.now();
        let item = InboxItem::Stuck {
            at: since + 2 * HOUR + Duration::from_secs(300),
            work: vec![StuckWork::Queue {
                worker: f.backend,
                tasks: vec![f.schema, f.api],
                since,
            }],
        };
        let text = crate::pack::describe(b.state(), f.tech, &item);
        assert!(text.starts_with("Work under you is stuck"), "{text}");
        assert!(text.contains("2 tasks waiting in the queue of"), "{text}");
        assert!(text.contains("for 2h 5m"), "{text}");
        let (schema, api) = (
            text.find(&f.schema.to_string()).unwrap(),
            text.find(&f.api.to_string()).unwrap(),
        );
        assert!(schema < api, "in the order they start: {text}");
        assert!(text.contains(&format!("Agent: {}", f.backend)), "{text}");
    }
}
