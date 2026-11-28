//! Warm drivers between turns: how long one stays warm, when it is compacted, and when it ends.
//!
//! A driver whose turn ends stays warm for its model's prompt cache lifetime, so a task that
//! arrives meanwhile finds the cache. Between tasks it is retired once its context passes the
//! daemon's share of the window, once it has carried the daemon's number of tasks, or once it is
//! older than the daemon's age. After a task it carried is accepted it is compacted before its next
//! turn if its harness can, and retired if not, which [`crate::choose`] decides. Retiring needs no
//! last turn: an idle agent has reported its task and a
//! waiting one wrote its progress note when it called `wait`, and the next driver starts from a
//! start pack that carries both.

use std::time::Duration;

use x100_core::capacity::Account;
use x100_core::driver::{Driver, PlannedReason, RetireReason};
use x100_core::fold::{DaemonState, DriverRecord, ProjectState};
use x100_core::id::DriverId;
use x100_core::money::Percent;
use x100_core::task::TaskState;
use x100_core::time::Timestamp;

use crate::choose::{Warm, unfit};
use crate::rules::{Ask, Candidate, ceo_builder_selection};
use crate::world::World;

/// Whether the project has any active (in progress, in review, or promoting) task.
pub fn has_active_tasks(project: &ProjectState) -> bool {
    project.tasks().any(|t| {
        matches!(
            t.state,
            TaskState::InProgress(_) | TaskState::InReview(..) | TaskState::Promoting(..)
        )
    })
}

/// How long a driver stays warm when its harness no longer lists its model.
pub const DEFAULT_WARM: Duration = Duration::from_secs(300);

/// Cache lifetime assumed when a driver reports long-TTL cache writes (`cache_write_long > 0`).
pub const LONG_CACHE_LIFETIME: Duration = Duration::from_secs(60 * 60);

/// What to do with a warm driver now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upkeep {
    Keep,
    End(RetireReason),
}

/// When `driver`'s warm period ends if its turn ends at `now`: its model's cache lifetime later.
pub fn warm_until(daemon: &DaemonState, driver: &Driver, now: Timestamp) -> Timestamp {
    warm_until_with(daemon, driver, now, None)
}

/// When `driver`'s warm period ends if its turn ends at `now`, taking the longer of the model's
/// published cache lifetime and any longer TTL observed from the provider's usage (such as a
/// one-hour cache write).
pub fn warm_until_with(
    daemon: &DaemonState,
    driver: &Driver,
    now: Timestamp,
    observed: Option<Duration>,
) -> Timestamp {
    let published = daemon
        .harness(driver.harness)
        .and_then(|h| h.models.iter().find(|m| m.model == driver.model))
        .map_or(DEFAULT_WARM, |m| m.cache_lifetime);
    let lifetime = observed.map_or(published, |o| published.max(o));
    now + lifetime
}

/// What becomes of a driver between turns: asked as its turn ends, or of a warm one when the
/// project's settings change. A driver that has already ended is kept, which changes nothing.
pub fn upkeep(world: &World, warm: &Warm) -> Upkeep {
    let Some(rec) = world.project.driver(warm.driver) else {
        return Upkeep::Keep;
    };
    if !rec.state.is_live() {
        return Upkeep::Keep;
    }
    let d = &rec.driver;
    let Some(project) = world.project.project() else {
        return Upkeep::Keep;
    };
    let Some(range) = project.team.effort(d.agent) else {
        return Upkeep::Keep;
    };
    let Some(payer) = project.team.payer(d.agent) else {
        return Upkeep::Keep;
    };
    // Between turns only a spent window retires it: whether the agent's next turn may use what is
    // left of one is decided when that turn is.
    let mut ask = Ask::new(*world, project, range, range.min(), payer, Percent::ALL);
    if d.agent == project.ceo {
        let (model, effort) = ceo_builder_selection(world.project);
        ask.model = model;
        ask.effort = effort;
    }
    if ask.model.is_none() {
        ask.pin = world.project.agent(d.agent).and_then(|a| a.driver.clone());
    }
    let c = Candidate {
        harness: d.harness,
        model: &d.model,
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
        .agent(d.agent)
        .is_some_and(|a| a.open_tasks.is_empty());
    match worn(world, rec, warm).filter(|_| between_tasks) {
        Some(reason) => Upkeep::End(reason),
        None => Upkeep::Keep,
    }
}

/// Why a healthy driver whose agent is mid-task should hand the task to another driver before
/// the agent's next turn, or `None` if it may go on: its task's effort or its agent's range no
/// longer holds it, the builder disallowed it, or its context passed the daemon's share of the
/// window. One whose harness and model cool off is not handed off, since its provider is what
/// fails; [`upkeep`] retires it.
pub fn hand_off(world: &World, driver: DriverId) -> Option<PlannedReason> {
    let rec = world.project.driver(driver)?;
    let d = &rec.driver;
    let project = world.project.project()?;
    let range = project.team.effort(d.agent)?;
    let payer = project.team.payer(d.agent)?;
    let needs = crate::rules::needs(world.project, d.agent, range);
    let mut ask = Ask::new(*world, project, range, needs, payer, Percent::ALL);
    if d.agent == project.ceo {
        let (model, effort) = ceo_builder_selection(world.project);
        ask.model = model;
        ask.effort = effort;
    }
    if ask.model.is_none() {
        ask.pin = world.project.agent(d.agent).and_then(|a| a.driver.clone());
    }
    let c = Candidate {
        harness: d.harness,
        model: &d.model,
        effort: d.effort,
        price: None,
        machine: d.machine,
        login: None,
        account: None,
        holds_slot: true,
    };
    if ask.model.as_ref().is_some_and(|wanted| d.model != *wanted) {
        return Some(PlannedReason::Disallowed);
    }
    if crate::rules::effort(&ask, &c).is_err() {
        return Some(if range.contains(d.effort) {
            PlannedReason::EffortChanged
        } else {
            PlannedReason::RangeNarrowed
        });
    }
    if !crate::rules::pin_matches(&ask, d.harness, &d.model)
        || crate::rules::allowed(&ask, &c).is_err()
    {
        return Some(PlannedReason::Disallowed);
    }
    context_full(world, rec).then_some(PlannedReason::ContextFull)
}

fn context_full(world: &World, rec: &DriverRecord) -> bool {
    let share = world.daemon.settings().retire_at_context.value();
    rec.context.is_some_and(|fill| {
        u128::from(fill.used) * 100 > u128::from(fill.window) * u128::from(share)
    })
}

/// The daemon's thresholds for retiring a driver, the first one it has passed.
/// The chief keeps higher session permanence while the project has active tasks, retiring only
/// when its context fills rather than on task count or short age thresholds.
pub(crate) fn worn(world: &World, rec: &DriverRecord, warm: &Warm) -> Option<RetireReason> {
    let settings = world.daemon.settings();
    if context_full(world, rec) {
        return Some(RetireReason::ContextFull);
    }
    let chief_with_active_work = world
        .project
        .project()
        .is_some_and(|p| p.ceo == rec.driver.agent)
        && has_active_tasks(world.project);
    if chief_with_active_work {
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
