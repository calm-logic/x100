use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::Priority;
use x100_core::codebase::BranchStatus;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::run::{
    self, Handoff, HandoffCause, InFlight, Incompatible, NextTask, PlannedReason, RetireReason,
};
use x100_core::task::TaskEvent;
use x100_core::time::Timestamp;
use x100_router::{Compact, Need, Warm};

use crate::connection::Cmd;
use crate::route::{self, Planned};
use crate::store::blocking;

use super::{Live, LiveState, Loop, Slot};

fn by_task(
    s: &x100_core::fold::ProjectState,
    a: &x100_core::fold::AgentRecord,
    live: &[Slot],
    items: Vec<InboxItemId>,
) -> std::collections::BTreeMap<Option<TaskId>, Vec<InboxItemId>> {
    let mut grouped: std::collections::BTreeMap<Option<TaskId>, Vec<InboxItemId>> =
        Default::default();
    if s.is_lead(a.id) {
        grouped.insert(None, items);
        return grouped;
    }
    if let Some(review) = s.review_run_of(a.id) {
        grouped.insert(review.run.task, items);
        return grouped;
    }
    let held = |t: &TaskId| !run::assignment_over(a.id, s.task(*t).map(|r| &r.state));
    for id in items {
        let own = |task: &TaskId| {
            s.ancestry(*task).into_iter().find(|t| {
                held(t)
                    && (a.open_tasks.contains(t)
                        || s.task_branches(*t)
                            .any(|b| b.worker == a.id && b.status == BranchStatus::Active))
            })
        };
        let task = a.items.get(&id).and_then(|item| match item {
            InboxItem::Task { task } => Some(*task).filter(held),
            InboxItem::Nudge { task, .. }
            | InboxItem::Comment {
                on: x100_core::comment::Target::Task(task),
                ..
            }
            | InboxItem::Report { task }
            | InboxItem::Reviewed { task, .. }
            | InboxItem::Landed { task }
            | InboxItem::Stopped { task }
            | InboxItem::NotMerged { task, .. }
            | InboxItem::CouldNotStart { task, .. }
            | InboxItem::TurnFailed {
                task: Some(task), ..
            } => own(task),
            _ => None,
        });
        grouped.entry(task).or_default().push(id);
    }
    if let Some(loose) = grouped.remove(&None) {
        let open = |t: &Option<TaskId>| t.is_none_or(|t| a.open_tasks.contains(&t));
        let runs_on = |t: &Option<TaskId>| match t {
            Some(t) => held(t),
            None => a.open_tasks.is_empty(),
        };
        let handed = s
            .branches()
            .filter(|b| b.worker == a.id && b.status == BranchStatus::Active)
            .filter_map(|b| b.task.filter(held))
            .filter_map(|t| Some((s.task(t)?.seq, t)))
            .max()
            .map(|(_, t)| Some(t));
        let home = live
            .iter()
            .filter(|(agent, t)| *agent == a.id && runs_on(t))
            .map(|(_, t)| (!open(t), *t))
            .min()
            .map(|(_, t)| t)
            .or_else(|| a.open_tasks.last().map(|t| Some(*t)))
            .or_else(|| grouped.keys().next().copied())
            .or(handed)
            .unwrap_or(None);
        grouped.entry(home).or_default().extend(loose);
    }
    grouped
}

pub(super) fn could_help(event: &ProjectEvent) -> bool {
    matches!(
        event,
        ProjectEvent::SettingChanged(_)
            | ProjectEvent::Task {
                event: TaskEvent::EffortChanged(_),
                ..
            }
    )
}

impl Loop {
    pub(super) async fn evaluate(&mut self) {
        if self
            .shared
            .turns_held
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let serial = self.shared.serial;
        let now = self.shared.clock.now();
        if serial && self.pool.live.values().any(|l| l.state != LiveState::Warm) {
            return;
        }
        let skip: HashSet<AgentId> = self
            .no_room
            .iter()
            .chain(self.held.keys())
            .chain(&self.refused)
            .chain(&self.waiting_for_removal)
            .copied()
            .collect();
        let ctx = Arc::clone(&self.ctx);
        let warm: HashMap<Slot, Warm> = self
            .pool
            .live
            .iter()
            .filter(|(_, l)| l.state == LiveState::Warm)
            .map(|(s, l)| (*s, l.warm()))
            .collect();
        let resuming: HashSet<AgentId> = self.handoffs.keys().map(|(a, _)| *a).collect();
        let live: Vec<Slot> = self.pool.live.keys().copied().collect();
        let shared = Arc::clone(&self.shared);
        let (delegators, mut waiting): (_, Vec<_>) = blocking(move || {
            ctx.store.log.with_state(|s| {
                let delegators = shared
                    .daemon
                    .with_state(|d| x100_router::Delegators::of(s, d));
                if s.is_paused() {
                    return (delegators, Vec::new());
                }
                let mut out = Vec::new();
                for a in s
                    .agents()
                    .filter(|a| a.state != AgentState::Retired && !skip.contains(&a.id))
                    .filter(|a| s.stop_holding(a.id).is_none())
                    .filter(|a| s.review_run_of(a.id).is_none_or(|r| r.is_open()))
                {
                    let items: Vec<_> = a.inbox.waiting().collect();
                    if items.is_empty() {
                        continue;
                    }
                    let queued = matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_)));
                    let since = a.inbox.waiting_since();
                    for (task, items) in by_task(s, a, &live, items) {
                        if !items.iter().any(|i| a.inbox.wakes(*i)) {
                            continue;
                        }
                        let slot = (a.id, task);
                        let rank = queued.then(|| {
                            let need = Need {
                                agent: a.id,
                                task,
                                purpose: s.purpose_of(a.id, task),
                                warm: warm.get(&slot).cloned(),
                                avoid: Default::default(),
                                in_flight: resuming.contains(&a.id),
                                pick: Default::default(),
                                advisory_effort: None,
                                wider_than: None,
                                resumes: None,
                            };
                            x100_router::rank(s, &need)
                        });
                        let (priority, opened) = task
                            .and_then(|t| s.task(t))
                            .map_or((Priority::Normal, 0), |t| (t.priority, t.seq));
                        let order = (std::cmp::Reverse(priority), opened);
                        out.push((slot, items, (since, order), rank));
                    }
                }
                (delegators, out)
            })
        })
        .await;
        self.shared.fleet.delegators(self.ctx.id, delegators);
        waiting
            .sort_by_key(|(_, _, since, rank)| (rank.is_none(), std::cmp::Reverse(*rank), *since));
        for (slot, items, _, _) in waiting {
            if self.gate.claimed(slot.0) {
                self.waiting_for_removal.insert(slot.0);
                continue;
            }
            if self
                .pool
                .live
                .get(&slot)
                .is_some_and(|l| l.state != LiveState::Warm)
            {
                continue;
            }
            if !self.pool.live.contains_key(&slot) && !self.free_agent(slot.0).await {
                continue;
            }
            if self.turn(slot, items, now).await && serial {
                return;
            }
        }
    }

    async fn free_agent(&mut self, agent: AgentId) -> bool {
        let held: Vec<(Slot, LiveState)> = self
            .pool
            .live
            .iter()
            .filter(|((a, _), _)| *a == agent)
            .map(|(s, l)| (*s, l.state))
            .collect();
        if held.iter().any(|(_, state)| *state != LiveState::Warm) {
            return false;
        }
        for (other, _) in held {
            self.end(other, RetireReason::NextTask(NextTask::Kept), None)
                .await;
        }
        true
    }

    fn elsewhere(&self, slot: Slot, task: Option<TaskId>) -> Option<Slot> {
        let live = self.pool.live.get(&slot)?.lease.run;
        let (agent, slot_task) = slot;
        self.ctx.store.log.with_state(|s| {
            let key = s.run_task(agent, task);
            let open = s.open_run(agent, key).map(|r| r.run.id);
            (open != Some(live) || key != slot_task).then_some((agent, key))
        })
    }

    async fn turn(&mut self, slot: Slot, items: Vec<InboxItemId>, now: Timestamp) -> bool {
        let (agent, slot_task) = slot;
        if self.pool.live.contains_key(&slot) && !self.sandbox_current(slot).await {
            self.end(slot, RetireReason::SandboxChanged, None).await;
        }
        let advisory_effort = if !self.pool.live.contains_key(&slot) {
            crate::triage::route_turn(&self.shared, &self.ctx, agent, slot_task, &items).await
        } else {
            None
        };
        let warm = self.pool.live.get(&slot).map(Live::warm);
        let failed_on = self.failed_on.get(&agent).cloned();
        let too_long = self.too_long.get(&agent).copied();
        let in_flight = self.handoffs.contains_key(&slot);
        let resumes = self.resumes(slot, now);
        let (planned, task) = loop {
            let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
            let (warm_try, failed_try) = (warm.clone(), failed_on.clone());
            let resumes = resumes.clone();
            let (planned, task) = blocking(move || {
                route::decide(
                    &shared,
                    &ctx,
                    agent,
                    slot_task,
                    warm_try,
                    failed_try,
                    too_long,
                    in_flight,
                    advisory_effort,
                    resumes,
                    now,
                )
            })
            .await;
            let why = planned.as_ref().err().map_or(&[][..], Vec::as_slice);
            let slot_blocked = why.iter().any(|w| {
                matches!(
                    w,
                    Incompatible::LoginFull { .. }
                        | Incompatible::LoginKeptForDelegators { .. }
                        | Incompatible::MachineFull { .. }
                        | Incompatible::MemoryLow { .. }
                )
            });
            let login_blocked = why.iter().any(|w| {
                matches!(
                    w,
                    Incompatible::LoginFull { .. } | Incompatible::LoginKeptForDelegators { .. }
                )
            });
            if slot_blocked && let Some(victim) = self.lru_warm_victim(&[slot], login_blocked) {
                let why = if victim.0 == agent {
                    RetireReason::NextTask(NextTask::Kept)
                } else {
                    RetireReason::SlotNeeded
                };
                self.end(victim, why, None).await;
                continue;
            }
            break (planned, task);
        };
        let task = slot_task.or(task);
        match planned {
            Ok(Planned::Reuse {
                compact: Some(compact),
            }) => {
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(live) = self.pool.live.get_mut(&slot) {
                    live.state = LiveState::Busy;
                    live.warm_since = None;
                    let over = match compact {
                        Compact::OverShare(over) => Some(over),
                        Compact::Accepted => None,
                    };
                    let _ = live.cmds.send(Cmd::Compact(over));
                }
                true
            }
            Ok(Planned::Reuse { compact: None }) => {
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(to) = self.elsewhere(slot, task) {
                    return self.carry(slot, to, items, task).await;
                }
                if let Some(live) = self.pool.live.get_mut(&slot) {
                    live.state = LiveState::Busy;
                    live.warm_since = None;
                    live.compacted = false;
                    live.carried.extend(task);
                    let carried = live.carried.clone();
                    let _ = live.cmds.send(Cmd::Turn { items, carried });
                }
                true
            }
            Ok(Planned::Start {
                lease,
                choice,
                ending,
            }) => {
                if !self.begin_turn(agent) {
                    return false;
                }
                if let Some(to) = self.elsewhere(slot, task) {
                    let (why, over) = ending
                        .map_or((RetireReason::NextTask(NextTask::Kept), None), |e| {
                            (e.why, e.over)
                        });
                    self.end(slot, why, over).await;
                    self.start(to, lease, choice, items, task);
                    return true;
                } else if let Some(e) = ending {
                    if e.over.is_some() && task.is_some() {
                        self.handoffs.insert(
                            slot,
                            Handoff {
                                replaces: e.lease,
                                cause: HandoffCause::Planned(PlannedReason::ContextFull),
                                in_flight: InFlight::Nothing,
                            },
                        );
                    }
                    self.end(slot, e.why, e.over).await;
                }
                self.start(slot, lease, choice, items, task);
                true
            }
            Err(why) => {
                self.no_room.insert(agent);
                self.room_wait |= why.iter().any(|w| {
                    matches!(
                        w,
                        Incompatible::MemoryLow { .. }
                            | Incompatible::DiskLow { .. }
                            | Incompatible::BuildRoom { .. }
                    )
                });
                let deadline = (self.shared.settings)().default_wait_deadline;
                let shared = Arc::clone(&self.shared);
                self.commit(move |s, clock| {
                    shared
                        .daemon
                        .with_state(|d| route::no_room(s, d, clock, agent, why, deadline))
                })
                .await;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use x100_core::codebase::Branch;
    use x100_core::effort::Effort;
    use x100_core::git::CommitId;
    use x100_core::id::{BranchId, CodebaseId, InboxItemId};
    use x100_core::inbox::InboxItem;
    use x100_core::party::{Actor, Party};
    use x100_core::task::Assignment;
    use x100_core::testing::{LogBuilder, fernleaf};

    use super::*;

    #[test]
    fn a_report_on_a_task_handed_on_whole_goes_to_that_tasks_slot() {
        let f = fernleaf();
        let (worker, below) = (f.frontend, f.backend);
        let mut b = LogBuilder::after(f.log);
        let mut handed = Vec::new();
        for (n, title) in ["Hero", "Footer"].into_iter().enumerate() {
            let task = b.open_delegated(
                Party::Agent(f.lead),
                worker,
                title,
                "Build it.",
                Effort::Low,
            );
            b.push(
                Actor::Agent(worker),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::Delegated(Assignment::new(
                        Party::Agent(worker),
                        below,
                        Effort::Low,
                    )),
                },
            );
            b.push(
                Actor::Daemon,
                ProjectEvent::BranchCreated(Branch {
                    id: BranchId::from_u128(0xb0 + n as u128),
                    codebase: CodebaseId::primary(),
                    run: x100_core::id::RunId::from_u128(0xc0 + n as u128),
                    task: Some(task),
                    worker,
                    name: format!("x100/{worker}-{task}"),
                    base: CommitId("0".repeat(40)),
                    head: CommitId("0".repeat(40)),
                    status: BranchStatus::Active,
                }),
            );
            handed.push(task);
        }
        let s = b.state();
        let (first, second) = (handed[0], handed[1]);
        let mut a = s.agent(worker).unwrap().clone();
        assert!(!a.open_tasks.contains(&first), "handed on, it is not open");
        let (on_first, on_second) = (InboxItemId::from_u128(1), InboxItemId::from_u128(2));
        a.items.insert(on_first, InboxItem::Report { task: first });
        a.items
            .insert(on_second, InboxItem::Report { task: second });
        let live = [(worker, Some(first)), (worker, Some(second))];
        assert_eq!(
            by_task(s, &a, &live, vec![on_first, on_second]),
            BTreeMap::from([
                (Some(first), vec![on_first]),
                (Some(second), vec![on_second]),
            ])
        );
    }
}
