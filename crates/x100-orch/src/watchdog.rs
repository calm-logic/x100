use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::capacity::Priority;
use x100_core::comment::Said;
use x100_core::event::ProjectEvent;
use x100_core::fold::{AgentRecord, ProjectState, TaskRecord};
use x100_core::id::{AgentId, JobId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::party::{Actor, Party};
use x100_core::run::{RoomWait, RunEvent};
use x100_core::settings::DaemonSettings;
use x100_core::stuck::StuckWork;
use x100_core::task::{Outcome, ReviewState, TaskState};
use x100_core::time::{Clock, Timestamp};

use crate::ctx::Events;
use crate::ids::new_id;
use crate::settle::deliver;

pub(crate) const OPEN_TOO_LONG: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) const WAITS_ON_NOBODY: Duration = Duration::from_secs(10 * 60);

pub(crate) const REPORTS_SOON: Duration = Duration::from_secs(4 * 60);

pub(crate) const LAST_ALONE: Duration = Duration::from_secs(60);

pub(crate) const LAST_HAS_HAD: Duration = Duration::from_secs(8 * 60);

const SETTLE: Duration = Duration::from_secs(10 * 60);

const STALLED_FINAL_REVIEW: &str = "The final review of the finished work has been running past \
     the review time limit with no verdict. The work itself is reported and on main: look at it \
     and decide.";

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    review: Duration,
    lease: Duration,
    again: Duration,
    retire_after: Duration,
    retire_runs: u32,
}

impl Limits {
    pub fn of(s: &DaemonSettings) -> Self {
        Self {
            review: s.stuck_review_after,
            lease: s.stuck_connection_after,
            again: s.stuck_renudge_after,
            retire_after: s.retire_after_age,
            retire_runs: s.retire_after_tasks,
        }
    }
}

struct Candidate {
    manager: AgentId,
    work: StuckWork,
    due: Timestamp,
    priority: Priority,
    seq: usize,
}

pub(crate) struct Sweep {
    pub nudges: Vec<(AgentId, Vec<StuckWork>)>,
    pub retire: Vec<AgentId>,
    pub stalled_finals: Vec<(AgentId, RunId)>,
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
    let mut retire = Vec::new();
    let mut stalled_finals = Vec::new();
    let mut next: Option<Timestamp> = None;
    let mut soonest = |at: Timestamp| next = Some(next.map_or(at, |n| n.min(at)));
    if !state.is_paused() {
        for (agent, run, due) in final_review_deadlines(state, limits) {
            if due <= now {
                stalled_finals.push((agent, run));
            } else {
                soonest(due);
            }
        }
    }
    let retiring = state
        .agents()
        .filter(|_| !state.is_paused())
        .filter_map(|a| {
            Some((
                a.id,
                state.retires_at(a.id, limits.retire_after, limits.retire_runs)?,
            ))
        });
    for (agent, at) in retiring {
        match (at <= now, state.holds_live_lease(agent)) {
            (true, false) => retire.push(agent),
            (true, true) => {}
            (false, _) => soonest(at),
        }
    }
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
    Sweep {
        nudges,
        retire,
        stalled_finals,
        next,
    }
}

fn final_review_deadlines(
    state: &ProjectState,
    limits: Limits,
) -> Vec<(AgentId, RunId, Timestamp)> {
    let mut out = Vec::new();
    for t in state.tasks() {
        let TaskState::InReview(a, _, ReviewState::Requested) = &t.state else {
            continue;
        };
        if a.delegator != Party::Builder
            || state.reflection_of(t.task.id).is_some()
            || state.stop_covering(t.task.id).is_some()
        {
            continue;
        }
        let Some(run) = state
            .open_review_of(t.task.id)
            .filter(|r| r.cannot_see.is_none() && state.stop_holding(r.run.agent).is_none())
        else {
            continue;
        };
        let Some(lease) = state
            .live_lease_of(run.run.id)
            .and_then(|id| state.lease(id))
        else {
            continue;
        };
        let Some(started) = lease
            .turn_started
            .or_else(|| (lease.turns > 0).then_some(lease.started))
        else {
            continue;
        };
        let commented = t
            .thread
            .iter()
            .rev()
            .find(|e| {
                e.comment()
                    .is_some_and(|c| c.by == Party::Agent(run.run.agent))
            })
            .map(|e| e.at);
        let since = [
            Some(started),
            run.looked_again,
            commented,
            state.resumed_at(),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(started);
        out.push((run.run.agent, run.run.id, since + limits.review));
    }
    out
}

fn candidates(state: &ProjectState, limits: Limits) -> Vec<Candidate> {
    let retired = |agent: AgentId| {
        state
            .agent(agent)
            .is_some_and(|a| a.state == x100_core::agent::AgentState::Retired)
    };
    let manager = |agent: AgentId| {
        state
            .parent_of(agent)
            .filter(|m| !retired(*m) && !retired(agent))
    };
    let mut out = Vec::new();
    for t in state.tasks() {
        let TaskState::InReview(a, report, ReviewState::Requested) = &t.state else {
            continue;
        };
        let Party::Agent(delegator) = a.delegator else {
            continue;
        };
        if state.reflection_of(t.task.id).is_some()
            || state.stop_covering(t.task.id).is_some()
            || state.cannot_see_on(t.task.id).is_some()
            || retired(delegator)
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
    let on_nobody: Vec<_> = state
        .agents()
        .filter_map(|a| waits_on_nobody(state, a))
        .collect();
    let lead = state
        .project()
        .map(|p| p.lead)
        .filter(|lead| on_nobody.iter().all(|c| c.manager != *lead));
    out.extend(on_nobody);
    let open: Vec<_> = state
        .tasks()
        .filter(|t| matches!(t.state, TaskState::Open))
        .filter(|t| state.reflection_of(t.task.id).is_none())
        .collect();
    if let (Some(lead), Some(oldest)) = (lead, open.iter().min_by_key(|t| (t.opened, t.seq))) {
        out.push(Candidate {
            manager: lead,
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
    for t in state.tasks() {
        let Some(a) = t.state.assignment().filter(|_| !t.state.is_finished()) else {
            continue;
        };
        let Party::Agent(reviewer) = a.reviewer() else {
            continue;
        };
        if retired(reviewer) || t.state.approved() {
            continue;
        }
        let gone = if retired(a.assignee) {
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
    out.extend(state.tasks().filter_map(|t| unreported(state, t)));
    out.extend(state.tasks().filter_map(|t| last_part(state, t)));
    for a in state.agents() {
        let Some(m) = manager(a.id) else {
            continue;
        };
        if state.stop_holding(a.id).is_some() {
            continue;
        }
        let waiting = match &a.state {
            AgentState::Waiting(Waiting::ForRoom(why)) => {
                let wait = RoomWait::of(why);
                let since = state.room_wait_since(a.id);
                match (wait, since) {
                    (_, None) => None,
                    (RoomWait::Queued { expected: Some(at) }, Some(since)) => {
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
                work: StuckWork::Room {
                    agent: a.id,
                    held,
                    since,
                },
                due: from + limits.lease,
                priority,
                seq,
            });
        }
    }
    out
}

fn unreported(state: &ProjectState, whole: &TaskRecord) -> Option<Candidate> {
    let since = state.every_part_in_since(whole.task.id)?;
    let holder = whole.state.assignment()?.assignee;
    let works = state
        .agent(holder)
        .is_some_and(|a| a.state == AgentState::Working);
    (works && state.stop_holding(holder).is_none()).then(|| Candidate {
        manager: holder,
        work: StuckWork::Unreported {
            task: whole.task.id,
            since,
        },
        due: since + REPORTS_SOON,
        priority: whole.priority,
        seq: whole.seq,
    })
}

fn last_part(state: &ProjectState, part: &TaskRecord) -> Option<Candidate> {
    let since = state.last_part_since(part.task.id)?;
    let holder = part.state.assignment()?.assignee;
    let started = state.task_run(holder, part.task.id)?.opened;
    let works = state
        .agent(holder)
        .is_some_and(|a| a.state == AgentState::Working);
    (works && state.stop_holding(holder).is_none()).then(|| Candidate {
        manager: holder,
        work: StuckWork::LastPart {
            task: part.task.id,
            since,
        },
        due: (since + LAST_ALONE).max(started + LAST_HAS_HAD),
        priority: part.priority,
        seq: part.seq,
    })
}

fn waits_on_nobody(state: &ProjectState, a: &AgentRecord) -> Option<Candidate> {
    let wait = a.waits.values().next()?;
    let opened = state.job(wait.deadline_job)?.scheduled;
    let asks_the_builder = state.is_lead(a.id) && state.open_questions().next().is_some()
        || state.held_actions().any(|held| held.action.agent == a.id);
    let runs_something = !a.processes.is_empty()
        || state
            .live_leases()
            .any(|l| l.run.agent == a.id && l.background);
    let comes_back = state.jobs_of(a.id).next().is_some();
    if asks_the_builder || runs_something || comes_back || state.stop_holding(a.id).is_some() {
        return None;
    }
    let under: Vec<_> = a
        .open_tasks
        .iter()
        .flat_map(|t| below(state, *t))
        .filter(|t| !t.state.is_finished() && state.reflection_of(t.task.id).is_none())
        .collect();
    let all_planned = under
        .iter()
        .all(|t| matches!(t.state, TaskState::Open) && !t.assigned_to_builder);
    if !all_planned || works_under(state, a.id) {
        return None;
    }
    let oldest = under.iter().min_by_key(|t| (t.opened, t.seq))?;
    let last_said = under
        .iter()
        .filter_map(|t| Some(t.thread.last()?.at))
        .chain(under.iter().map(|t| t.opened))
        .fold(opened, Ord::max);
    let tasks: BTreeSet<TaskId> = under.iter().map(|t| t.task.id).collect();
    Some(Candidate {
        manager: a.id,
        work: StuckWork::Open {
            tasks: tasks.into_iter().collect(),
            since: oldest.opened,
        },
        due: last_said + WAITS_ON_NOBODY,
        priority: under
            .iter()
            .map(|t| t.priority)
            .max()
            .unwrap_or(Priority::Normal),
        seq: oldest.seq,
    })
}

fn works_under(state: &ProjectState, agent: AgentId) -> bool {
    state.agents().any(|a| {
        a.id != agent
            && matches!(
                a.state,
                AgentState::Working | AgentState::Waiting(Waiting::ForRoom(_))
            )
            && state.descends_from(a.id, agent)
    })
}

fn below(state: &ProjectState, task: TaskId) -> Vec<&TaskRecord> {
    let mut to_visit: Vec<TaskId> = state
        .task(task)
        .map(|t| t.children.clone())
        .unwrap_or_default();
    let mut found = Vec::new();
    while let Some(id) = to_visit.pop() {
        let Some(t) = state.task(id) else {
            continue;
        };
        to_visit.extend(t.children.iter().copied());
        found.push(t);
    }
    found
}

fn going_under(state: &ProjectState, task: TaskId) -> bool {
    below(state, task).iter().any(|t| {
        matches!(
            t.state,
            TaskState::Pending(_) | TaskState::InProgress(_) | TaskState::InReview(..)
        )
    })
}

pub(crate) fn tick(state: &ProjectState, clock: &dyn Clock, limits: Limits) -> Events {
    if state.is_paused() {
        return Vec::new();
    }
    let now = clock.now();
    let mut out = Vec::new();
    let found = sweep(state, now, limits);
    for (manager, work) in found.nudges {
        out.push(deliver(clock, manager, InboxItem::Stuck { at: now, work }));
    }
    out.extend(found.retire.into_iter().map(|agent| {
        (
            Actor::Daemon,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Retired,
            },
        )
    }));
    out.extend(found.stalled_finals.into_iter().map(|(agent, run)| {
        (
            Actor::Agent(agent),
            ProjectEvent::Run {
                run,
                event: RunEvent::CannotSee {
                    what: STALLED_FINAL_REVIEW.to_owned(),
                },
            },
        )
    }));
    out
}

pub(crate) fn armed(state: &ProjectState, clock: &dyn Clock, limits: Limits) -> Events {
    let now = clock.now();
    let found = sweep(state, now, limits);
    let want =
        if found.nudges.is_empty() && found.retire.is_empty() && found.stalled_finals.is_empty() {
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
    use x100_core::event::ProjectEvent;
    use x100_core::harness::Login;
    use x100_core::id::MachineId;
    use x100_core::money::Percent;
    use x100_core::party::Actor;
    use x100_core::run::Incompatible;
    use x100_core::stuck::StuckWork;
    use x100_core::testing::{LogBuilder, fernleaf};

    use super::{Limits, Sweep, sweep};

    const HOUR: Duration = Duration::from_secs(3600);
    const MINUTE: Duration = Duration::from_secs(60);

    fn limits() -> Limits {
        Limits {
            review: 100 * HOUR,
            lease: HOUR,
            again: 4 * HOUR,
            retire_after: 1000 * HOUR,
            retire_runs: 1000,
        }
    }

    fn leases(found: &Sweep) -> Vec<(x100_core::id::AgentId, StuckWork)> {
        found
            .nudges
            .iter()
            .flat_map(|(m, work)| {
                work.iter()
                    .filter(|w| matches!(w, StuckWork::Room { .. }))
                    .map(|w| (*m, w.clone()))
            })
            .collect()
    }

    fn waits(b: &mut LogBuilder, agent: x100_core::id::AgentId, why: Vec<Incompatible>) {
        b.push(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::NoRoom(why),
            },
        );
    }

    fn told(b: &mut LogBuilder, manager: x100_core::id::AgentId, at: x100_core::time::Timestamp) {
        let found = sweep(b.state(), at, limits());
        let (_, work) = found
            .nudges
            .into_iter()
            .find(|(m, _)| *m == manager)
            .expect("a nudge for the manager");
        b.deliver(manager, x100_core::inbox::InboxItem::Stuck { at, work });
    }

    #[test]
    fn new_stuck_work_waits_for_the_set_to_settle_and_an_unread_nudge() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let full = Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        };
        let manager = b.state().parent_of(f.backend).unwrap();
        let other = b
            .state()
            .children(manager)
            .into_iter()
            .find(|a| *a != f.backend)
            .expect("a second agent under the manager");
        waits(&mut b, f.backend, vec![full.clone()]);
        b.advance(5 * MINUTE);
        b.deliver(other, x100_core::inbox::InboxItem::Task { task: f.api });
        waits(&mut b, other, vec![full]);
        b.advance(HOUR - 5 * MINUTE);
        let first = b.now();
        told(&mut b, manager, first);
        let live = b
            .state()
            .live_leases()
            .find(|d| d.run.agent == manager)
            .map(|d| d.lease);
        let d = live.unwrap_or_else(|| {
            let backend = b.state().lease(f.backend_lease).unwrap().grant.clone();
            let on = x100_core::harness::HarnessModel {
                harness: backend.harness,
                model: backend.model,
            };
            let effort = b.state().project().unwrap().settings.effort.min();
            b.grant_lease(manager, on, effort, x100_core::run::LeaseStart::Wake)
        });
        b.turn(d, 1_000, |_| {});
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
        let settled = sweep(b.state(), settles, limits());
        assert_eq!(leases(&settled).len(), 2, "both told in one nudge");
        b.advance(super::SETTLE);
        told(&mut b, manager, settles);
        assert!(
            sweep(b.state(), first + 10 * HOUR, limits())
                .nudges
                .is_empty()
        );
    }

    #[test]
    fn a_wait_for_a_connection_is_stuck_past_the_threshold_and_told_to_the_agents_manager() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let full = Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        };
        waits(&mut b, f.backend, vec![full]);
        let since = b.now();
        let manager = b.state().parent_of(f.backend).unwrap();
        let before = sweep(b.state(), since + HOUR - Duration::from_secs(1), limits());
        assert!(leases(&before).is_empty());
        assert!(before.next.is_some_and(|n| n <= since + HOUR));
        let at = sweep(b.state(), since + HOUR, limits());
        assert_eq!(
            leases(&at),
            [(
                manager,
                StuckWork::Room {
                    agent: f.backend,
                    held: false,
                    since
                }
            )]
        );
    }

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
        assert!(leases(&sweep(b.state(), since + 2 * HOUR, limits())).is_empty());
        assert!(
            leases(&sweep(
                b.state(),
                resets + HOUR - Duration::from_secs(1),
                limits()
            ))
            .is_empty()
        );
        assert_eq!(
            leases(&sweep(b.state(), resets + HOUR, limits()))
                .into_iter()
                .map(|(_, w)| w)
                .collect::<Vec<_>>(),
            [StuckWork::Room {
                agent: f.backend,
                held: false,
                since
            }]
        );
    }

    fn docs_under_backend(
        b: &mut LogBuilder,
        lease: x100_core::run::Lease,
    ) -> (x100_core::id::TaskId, x100_core::id::AgentId) {
        let mut docs = None;
        b.turn(lease, 1_000, |b| {
            docs = Some(b.delegate(
                lease,
                "Docs",
                "Write the API docs",
                "Docs.",
                x100_core::effort::Effort::Low,
            ));
        });
        docs.unwrap()
    }

    fn loose(b: &mut LogBuilder, lead: x100_core::id::AgentId) -> x100_core::id::AgentId {
        let id = b.id(x100_core::id::AgentId::new);
        b.push(
            Actor::Agent(lead),
            ProjectEvent::AgentAdded(x100_core::agent::Agent {
                id,
                name: "Loose".into(),
            }),
        );
        id
    }

    fn stopped(b: &mut LogBuilder, agent: x100_core::id::AgentId, lease: x100_core::run::Lease) {
        b.advance(MINUTE);
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::Stopped(
                    x100_core::run::StopReason::DaemonRestarted,
                ),
            },
        );
        if matches!(
            b.state().agent(agent).unwrap().state,
            x100_core::agent::AgentState::Working | x100_core::agent::AgentState::Waiting(_)
        ) {
            b.push(
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::WentIdle,
                },
            );
        }
    }

    #[test]
    fn a_stuck_wait_is_told_to_the_parent_runs_agent_or_else_the_lead() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let (_, docs) = docs_under_backend(&mut b, f.backend_lease);
        let loose = loose(&mut b, f.lead);
        let full = Incompatible::MachineFull {
            machine: MachineId::from_u128(1),
        };
        b.deliver(loose, x100_core::inbox::InboxItem::Task { task: f.api });
        waits(&mut b, docs, vec![full.clone()]);
        waits(&mut b, loose, vec![full]);
        let since = b.now();
        let found = leases(&sweep(b.state(), since + HOUR, limits()));
        let told = |agent| {
            found
                .iter()
                .find(|(_, w)| matches!(w, StuckWork::Room { agent: a, .. } if *a == agent))
                .map(|(m, _)| *m)
        };
        assert_eq!(told(docs), Some(f.backend), "Docs' run is under Backend's");
        assert_eq!(told(loose), Some(f.lead), "no run: the lead hears of it");
    }

    #[test]
    fn an_agent_with_no_open_run_retires_after_the_age_and_one_with_an_open_run_does_not() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let (_, docs) = docs_under_backend(&mut b, f.backend_lease);
        let loose = loose(&mut b, f.lead);
        let joined = b.now();
        let limits = Limits {
            retire_after: 4 * HOUR,
            ..limits()
        };
        let early = sweep(b.state(), joined + 4 * HOUR - MINUTE, limits);
        assert!(!early.retire.contains(&loose));
        assert!(early.next.is_some_and(|n| n <= joined + 4 * HOUR));
        let due = sweep(b.state(), joined + 4 * HOUR, limits);
        assert!(due.retire.contains(&loose), "{:?}", due.retire);
        assert!(!due.retire.contains(&docs), "Docs' run is open");
        assert!(!due.retire.contains(&f.lead));
        let later = sweep(b.state(), joined + 1000 * HOUR, limits);
        assert!(!later.retire.contains(&docs), "an open run never retires");

        b.advance(4 * HOUR);
        let clock = x100_core::time::FakeClock::new(b.now());
        for (by, event) in super::tick(b.state(), &clock, limits) {
            b.push(by, event);
        }
        let s = b.state();
        assert_eq!(
            s.agent(loose).unwrap().state,
            x100_core::agent::AgentState::Retired
        );
        assert!(
            !s.children(f.lead).contains(&loose),
            "the views leave it out"
        );
        assert!(super::sweep(s, b.now(), limits).retire.is_empty());
    }

    #[test]
    fn an_agent_whose_only_open_run_is_on_no_task_retires_once_it_was_quiet_for_the_age() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let loose = loose(&mut b, f.lead);
        let run = b.id(x100_core::id::RunId::new);
        b.push(
            Actor::Daemon,
            ProjectEvent::RunOpened(x100_core::run::Run {
                id: run,
                agent: loose,
                purpose: x100_core::run::RunPurpose::Work,
                task: None,
                parent: None,
                continues: None,
            }),
        );
        let grant = x100_core::testing::grant(
            x100_core::testing::sonnet(),
            x100_core::effort::Effort::Low,
            x100_core::run::LeaseStart::Wake,
        );
        let lease = b.grant_in(run, grant);
        b.advance(HOUR);
        stopped(&mut b, loose, lease);
        let quiet = b.now();
        let limits = Limits {
            retire_after: 4 * HOUR,
            ..limits()
        };
        assert!(b.state().run(run).unwrap().is_open());
        let early = sweep(b.state(), quiet + 4 * HOUR - MINUTE, limits);
        assert!(!early.retire.contains(&loose));
        let due = sweep(b.state(), quiet + 4 * HOUR, limits);
        assert!(due.retire.contains(&loose), "{:?}", due.retire);
    }

    #[test]
    fn a_review_run_that_told_the_builder_it_cannot_see_the_work_is_never_a_stuck_review() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let (task, docs) = docs_under_backend(&mut b, f.backend_lease);
        let lease = b.grant_lease(
            docs,
            x100_core::testing::sonnet(),
            x100_core::effort::Effort::Low,
            x100_core::run::LeaseStart::NewTask { task },
        );
        b.report(lease, task, "Docs written.");
        let reported = b.now();
        let at = reported + limits().review;
        let told_of_it = |b: &LogBuilder| {
            sweep(b.state(), at, limits())
                .nudges
                .into_iter()
                .any(|(manager, work)| {
                    manager == f.backend
                        && work
                            .iter()
                            .any(|w| matches!(w, StuckWork::Review { task: t, .. } if *t == task))
                })
        };
        assert!(
            told_of_it(&b),
            "a Review run silent past the limit is told to the delegator"
        );
        let run = b
            .state()
            .review_run_on(task)
            .expect("a Review run")
            .run
            .clone();
        b.push(
            Actor::Agent(run.agent),
            ProjectEvent::Run {
                run: run.id,
                event: x100_core::run::RunEvent::CannotSee {
                    what: "The docs site answers 502.".into(),
                },
            },
        );
        assert!(!told_of_it(&b), "one that waits on the builder is not told");
    }

    #[test]
    fn an_agent_retires_once_it_has_run_as_many_times_as_the_setting_says() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let (task, docs) = docs_under_backend(&mut b, f.backend_lease);
        let live = Limits {
            retire_after: 1000 * HOUR,
            retire_runs: 1,
            ..limits()
        };
        let lease = b.grant_lease(
            docs,
            x100_core::testing::sonnet(),
            x100_core::effort::Effort::Low,
            x100_core::run::LeaseStart::NewTask { task },
        );
        b.report(lease, task, "Docs written.");
        assert!(
            !sweep(b.state(), b.now() + 2000 * HOUR, live)
                .retire
                .contains(&docs),
            "its task is in review and its lease live"
        );
        stopped(&mut b, docs, lease);
        let merge = b.accept(f.backend_lease, task);
        let accepted = b.now();
        b.merge(merge, task, None);
        let quiet = b
            .state()
            .latest_run(docs)
            .and_then(|r| r.closed)
            .expect("its run closed with its task");
        assert!(quiet >= accepted && quiet <= b.now());
        assert_eq!(b.state().retires_at(docs, 1000 * HOUR, 1), Some(quiet));
        assert!(sweep(b.state(), quiet, live).retire.contains(&docs));
        assert_eq!(
            b.state().retires_at(docs, 1000 * HOUR, 2),
            Some(quiet + 1000 * HOUR)
        );
    }

    #[test]
    fn a_final_reviewer_without_a_live_turn_is_never_marked_stalled() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let task = b.open_delegated(
            x100_core::party::Party::Builder,
            f.lead,
            "Whole",
            "Ship it.",
            x100_core::effort::Effort::Low,
        );
        let live = b
            .state()
            .live_leases()
            .find(|d| d.run.agent == f.lead)
            .map(|d| d.lease);
        let lead_lease = live.unwrap_or_else(|| {
            b.grant_lease(
                f.lead,
                x100_core::testing::sonnet(),
                x100_core::effort::Effort::Low,
                x100_core::run::LeaseStart::Wake,
            )
        });
        b.report(lead_lease, task, "Done.");
        let reviewer = loose(&mut b, f.lead);
        let run_id = b.id(x100_core::id::RunId::new);
        b.push(
            Actor::Daemon,
            ProjectEvent::RunOpened(x100_core::run::Run {
                id: run_id,
                agent: reviewer,
                purpose: x100_core::run::RunPurpose::Review,
                task: Some(task),
                parent: None,
                continues: None,
            }),
        );
        let item = b.deliver(reviewer, x100_core::inbox::InboxItem::Report { task });
        waits(
            &mut b,
            reviewer,
            vec![Incompatible::MachineFull {
                machine: MachineId::from_u128(1),
            }],
        );
        let live = Limits {
            review: HOUR,
            ..limits()
        };
        assert!(
            sweep(b.state(), b.now() + 10 * HOUR, live)
                .stalled_finals
                .is_empty(),
            "a final reviewer with no live lease is not marked stalled"
        );
        let lease = b.grant_in(
            run_id,
            x100_core::testing::grant(
                x100_core::testing::sonnet(),
                x100_core::effort::Effort::Low,
                x100_core::run::LeaseStart::NewTask { task },
            ),
        );
        assert!(
            sweep(b.state(), b.now() + 10 * HOUR, live)
                .stalled_finals
                .is_empty(),
            "a final reviewer whose lease has not started a turn is not marked stalled"
        );
        b.advance(MINUTE);
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::TurnStarted { given: vec![item] },
            },
        );
        let started = b.now();
        assert_eq!(b.state().lease(lease).unwrap().turn_started, Some(started));
        assert!(
            sweep(b.state(), started + HOUR - MINUTE, live)
                .stalled_finals
                .is_empty()
        );
        assert_eq!(
            sweep(b.state(), started + HOUR, live).stalled_finals,
            vec![(reviewer, run_id)]
        );
    }
}
