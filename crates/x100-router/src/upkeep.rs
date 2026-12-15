use std::time::Duration;

use x100_core::capacity::Account;
use x100_core::fold::{DaemonState, LeaseRecord, ProjectState};
use x100_core::money::Percent;
use x100_core::run::Lease;
use x100_core::run::{LeaseGrant, PlannedReason, RetireReason, RunPurpose};
use x100_core::task::TaskState;
use x100_core::time::Timestamp;

use crate::choose::{Warm, unfit};
use crate::rules::{Ask, Candidate, pick_for};
use crate::world::World;

pub fn has_active_tasks(project: &ProjectState) -> bool {
    project
        .tasks()
        .any(|t| matches!(t.state, TaskState::InProgress(_) | TaskState::InReview(..)))
}

pub const DEFAULT_WARM: Duration = Duration::from_secs(300);

pub const LONG_CACHE_LIFETIME: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upkeep {
    Keep,
    End(RetireReason),
}

pub fn warm_until(daemon: &DaemonState, lease: &LeaseGrant, now: Timestamp) -> Timestamp {
    warm_until_with(daemon, lease, now, None)
}

pub fn warm_until_with(
    daemon: &DaemonState,
    lease: &LeaseGrant,
    now: Timestamp,
    observed: Option<Duration>,
) -> Timestamp {
    let published = daemon
        .harness(lease.harness)
        .and_then(|h| h.models.iter().find(|m| m.model == lease.model))
        .map_or(DEFAULT_WARM, |m| m.cache_lifetime);
    let lifetime = observed.map_or(published, |o| published.max(o));
    now + lifetime
}

pub fn upkeep(world: &World, warm: &Warm) -> Upkeep {
    let Some(rec) = world.project.lease(warm.lease) else {
        return Upkeep::Keep;
    };
    if !rec.state.is_live() {
        return Upkeep::Keep;
    }
    let (d, run) = (&rec.grant, &rec.run);
    let Some(project) = world.project.project() else {
        return Upkeep::Keep;
    };
    if world.project.run(run.id).is_some_and(|r| !r.is_open()) {
        return Upkeep::End(RetireReason::AssignmentEnded);
    }
    let range = project.settings.effort;
    let mut ask = Ask::new(
        *world,
        project,
        range,
        range.min(),
        Percent::ALL,
        world
            .project
            .image_assignment(run.agent, run.task, run.purpose),
    );
    let pick = pick_for(world.project, run.agent, run.purpose);
    ask.model = pick.model;
    ask.effort = pick.effort;
    let c = Candidate {
        harness: d.harness,
        model: &d.model,
        tier: world
            .daemon
            .model_tier(d.harness, &d.model)
            .unwrap_or(x100_core::harness::Tier::Mid),
        effort: d.effort,
        price: None,
        machine: d.machine,
        login: None,
        account: world.daemon.harness(d.harness).map(Account::of),
        holds_slot: true,
    };
    if let Err(why) = unfit(&ask, &c) {
        return Upkeep::End(why);
    }
    let between_tasks = world
        .project
        .agent(run.agent)
        .is_some_and(|a| a.open_tasks.is_empty());
    match worn(world, rec, warm).filter(|_| between_tasks) {
        Some(reason) => Upkeep::End(reason),
        None => Upkeep::Keep,
    }
}

pub fn hand_off(world: &World, lease: Lease) -> Option<PlannedReason> {
    let rec = world.project.lease(lease)?;
    let (d, run) = (&rec.grant, &rec.run);
    let project = world.project.project()?;
    let range = project.settings.effort;
    let pick = pick_for(world.project, run.agent, run.purpose);
    let assignment = run
        .task
        .and_then(|id| world.project.task(id))
        .or_else(|| world.project.current_task(run.agent))
        .and_then(|t| t.state.assignment());
    let needs = crate::rules::minimum_effort(assignment, range);
    let mut ask = Ask::new(
        *world,
        project,
        range,
        needs,
        Percent::ALL,
        world
            .project
            .image_assignment(run.agent, run.task, run.purpose),
    );
    let listed =
        run.purpose != RunPurpose::Review && assignment.is_some_and(|a| !a.models.is_empty());
    if ask.apply_pick(run.agent, &pick, listed, None).is_err() {
        return Some(PlannedReason::EffortChanged);
    }
    let c = Candidate {
        harness: d.harness,
        model: &d.model,
        tier: world
            .daemon
            .model_tier(d.harness, &d.model)
            .unwrap_or(x100_core::harness::Tier::Mid),
        effort: d.effort,
        price: None,
        machine: d.machine,
        login: None,
        account: None,
        holds_slot: true,
    };
    if ask.model.as_ref().is_some_and(|wanted| d.model != *wanted) {
        return Some(PlannedReason::Picked);
    }
    if crate::rules::effort(&ask, &c).is_err() {
        return Some(if range.contains(d.effort) {
            PlannedReason::EffortChanged
        } else {
            PlannedReason::RangeNarrowed
        });
    }
    if crate::rules::allowed(&ask, &c).is_err() {
        return Some(PlannedReason::Disallowed);
    }
    None
}

pub(crate) fn worn(world: &World, rec: &LeaseRecord, warm: &Warm) -> Option<RetireReason> {
    let settings = world.daemon.settings();
    let lead_with_active_work = world
        .project
        .project()
        .is_some_and(|p| p.lead == rec.run.agent)
        && has_active_tasks(world.project);
    if lead_with_active_work {
        return None;
    }
    if warm.carried.len() as u64 >= u64::from(settings.retire_after_tasks) {
        return Some(RetireReason::TooManyTasks);
    }
    if world.now.since(rec.started) >= settings.retire_after_age {
        return Some(RetireReason::TooOld);
    }
    None
}
