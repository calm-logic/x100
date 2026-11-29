//! The choice: the agent's warm driver if it is compatible, else the cheapest compatible new one,
//! else every reason nothing is.

use std::collections::BTreeSet;

use x100_core::capacity::Account;
use x100_core::driver::{Chosen, Incompatible, Purpose, RetireReason, Unfit};
use x100_core::effort::Effort;
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::{AgentId, DriverId, HarnessId, MachineId, TaskId};
use x100_core::ledger::Payer;

use crate::rank::rank;
use crate::rules::{self, Ask, Candidate, RULES};
use crate::upkeep::worn;
use crate::world::{World, slot};

/// A driver to start: the harness, model and effort, and where it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
    pub machine: MachineId,
    /// What chose it: the router, the builder's pick, or an entry of the task's list.
    pub chosen: Chosen,
}

/// The agent's live driver, between turns, as the orchestrator knows it. A driver never outlives
/// the daemon, so what the orchestrator holds in memory about it is complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warm {
    pub driver: DriverId,
    /// Every task it has had a turn on.
    pub carried: BTreeSet<TaskId>,
    /// A task it carried was accepted since it last compacted.
    pub accepted: bool,
}

/// Whose turn is being decided.
#[derive(Debug, Clone)]
pub struct Need {
    pub agent: AgentId,
    pub purpose: Purpose,
    pub warm: Option<Warm>,
    /// Harnesses and models whose drivers already failed on the agent's current task. A new
    /// driver avoids them while anything else is compatible, and falls back on them when nothing
    /// is, so the limit of three failures is what ends the attempts.
    pub avoid: BTreeSet<HarnessModel>,
    /// The agent's last driver ended mid-task, so its next turn carries on work in flight.
    pub in_flight: bool,
    /// The builder's pick in the chat for the chief's turns: the model and the effort, each
    /// `None` where the router chooses. It comes before the task's list.
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Give the turn to the agent's warm driver, compacting it first if a task it carried was
    /// accepted since it last compacted.
    Reuse { driver: DriverId, compact: bool },
    /// Start this driver, after ending the agent's warm one if there is one.
    Start {
        choice: Choice,
        ending: Option<Ending>,
    },
}

/// A warm driver that must be retired before its agent's next driver starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ending {
    pub driver: DriverId,
    pub why: RetireReason,
}

/// Decides `need`'s next turn. `Err` lists, rule by rule, every reason that excluded a driver, so
/// whoever is told can see what would help.
pub fn choose(world: &World, need: &Need) -> Result<Decision, Vec<Incompatible>> {
    let project = world
        .project
        .project()
        .ok_or_else(|| vec![Incompatible::NothingAllowed])?;
    let team = &project.team;
    let range = team
        .effort(need.agent)
        .ok_or_else(|| vec![Incompatible::NoEffortInRange])?;
    let payer = match need.purpose {
        Purpose::Work => team.payer(need.agent),
        Purpose::Lab { .. } => Some(Payer::Lab),
    }
    .ok_or_else(|| vec![Incompatible::NothingAllowed])?;
    let stops_at = rank(world.project, need).stops_at(world.daemon.settings());
    let mut ask = Ask::new(
        *world,
        project,
        range,
        rules::needs(world.project, need.agent, range),
        payer,
        stops_at,
    );
    ask.floor = crate::tier::floor(world, need.agent, need.purpose);
    ask.model = need.model.clone();
    ask.effort = need.effort;
    if ask.model.is_none() && ask.effort.is_none() {
        ask.list = rules::task_list(world.project, need.agent);
    }
    let mut ending = None;
    // The loop hears that a driver ended after its end is in the log and its room is back, so it
    // may still offer it as warm: a driver that has ended takes no turn and frees no room again.
    let warm = need.warm.as_ref().filter(|w| {
        world
            .project
            .driver(w.driver)
            .is_some_and(|r| r.state.is_live())
    });
    if let Some(warm) = warm {
        match keep(&ask, need.agent, warm) {
            Ok(compact) => {
                return ask
                    .budget()
                    .map(|()| Decision::Reuse {
                        driver: warm.driver,
                        compact,
                    })
                    .map_err(|r| vec![r]);
            }
            Err(why) => {
                ending = Some(Ending {
                    driver: warm.driver,
                    why,
                })
            }
        }
    }
    allocate(ask, ending, &need.avoid)
}

/// Whether the warm driver may take the next turn: rules 1 to 5 (it holds its room, and the
/// budget is the same for any driver), and, if the turn begins a task it has not carried, not
/// worn out by the daemon's thresholds. `Ok(true)` if it must compact first: a task it carried
/// was accepted, and compaction waits for the next turn, so a driver never needed again is not
/// paid to compact. One whose harness cannot compact is retired instead.
fn keep(ask: &Ask, agent: AgentId, warm: &Warm) -> Result<bool, RetireReason> {
    let Some(rec) = ask.world.project.driver(warm.driver) else {
        return Err(RetireReason::Unfit(Unfit::Disallowed));
    };
    let d = &rec.driver;
    let price = ask
        .world
        .daemon
        .harness(d.harness)
        .and_then(|h| h.models.iter().find(|m| m.model == d.model))
        .and_then(|m| m.levels.iter().find(|(e, _)| *e == d.effort))
        .map(|(_, p)| p);
    let c = Candidate {
        harness: d.harness,
        model: &d.model,
        effort: d.effort,
        price,
        machine: d.machine,
        login: None,
        account: ask.world.daemon.harness(d.harness).map(Account::of),
        holds_slot: true,
    };
    if ask.model.as_ref().is_some_and(|wanted| d.model != *wanted) {
        return Err(RetireReason::Unfit(Unfit::NotPicked));
    }
    if !rules::on_list(ask, d.harness, &d.model) {
        return Err(RetireReason::Unfit(Unfit::OffTheList));
    }
    if rules::effort(ask, &c).is_err() {
        return Err(RetireReason::Unfit(if ask.range.contains(d.effort) {
            Unfit::EffortChanged
        } else {
            Unfit::RangeNarrowed
        }));
    }
    unfit(ask, &c)?;
    let task = ask.world.project.current_task(agent).map(|t| t.task.id);
    let new_task = task.is_none_or(|t| !warm.carried.contains(&t));
    if let Some(reason) = worn(&ask.world, rec, warm).filter(|_| new_task) {
        return Err(reason);
    }
    if !warm.accepted || !should_compact(&ask.world, rec) {
        return Ok(false);
    }
    let compacts = ask
        .world
        .daemon
        .harness(d.harness)
        .is_some_and(|h| h.support.compaction);
    if compacts {
        Ok(true)
    } else {
        Err(RetireReason::CannotCompact)
    }
}

/// Whether a warm driver whose task was accepted has reached the daemon's `compact_at_context`
/// threshold. Below it, keeping the raw history preserves the provider's prompt cache; a threshold
/// of 0 compacts after every accepted task.
fn should_compact(world: &World, rec: &x100_core::fold::DriverRecord) -> bool {
    let share = world.daemon.settings().compact_at_context.value();
    if share == 0 {
        return true;
    }
    rec.context.is_some_and(|fill| {
        fill.window > 0
            && u128::from(fill.used) * 100 >= u128::from(fill.window) * u128::from(share)
    })
}

/// Rules 2 to 5 for a driver that is already running: one the builder turned off, one whose
/// harness is blocked, one whose harness and model are cooling off, or one whose account is past
/// where this work stops, takes no more turns.
pub(crate) fn unfit(ask: &Ask, c: &Candidate) -> Result<(), RetireReason> {
    rules::allowed(ask, c).map_err(|_| RetireReason::Unfit(Unfit::Disallowed))?;
    rules::blocked(ask, c).map_err(|_| RetireReason::Unfit(Unfit::HarnessBlocked))?;
    rules::cool_off(ask, c).map_err(|_| RetireReason::Unfit(Unfit::CoolingOff))?;
    rules::allowance(ask, c).map_err(|_| RetireReason::Unfit(Unfit::Allowance))
}

fn allocate(
    mut ask: Ask,
    ending: Option<Ending>,
    avoid: &BTreeSet<HarnessModel>,
) -> Result<Decision, Vec<Incompatible>> {
    let world = ask.world;
    // The warm driver's room is freed by ending it.
    if let Some(d) = ending.and_then(|e| world.project.driver(e.driver)) {
        ask.occupancy
            .free(&slot(world.daemon, d.driver.harness, d.driver.machine));
    }
    let picked = ask.model.is_some() || ask.effort.is_some();
    if picked {
        return cheapest(&ask, ending, avoid, Chosen::Pick);
    }
    let list = std::mem::take(&mut ask.list);
    if list.is_empty() {
        return cheapest(&ask, ending, avoid, Chosen::Router);
    }
    // The task's list, in its order: the first entry that fits, passing over the ones that
    // failed on the task while a later one fits, and then over none of them.
    let tries = |ask: &mut Ask, skip_failed: bool| {
        for (i, entry) in list.iter().enumerate() {
            ask.model = Some(entry.model.clone());
            ask.effort = Some(entry.effort);
            let (candidates, _) = rules::candidates(ask);
            let on: Vec<_> = candidates
                .into_iter()
                .filter(|c| entry.is(c.harness, c.model))
                .filter(|c| {
                    !skip_failed
                        || !avoid.contains(&HarnessModel {
                            harness: c.harness,
                            model: c.model.clone(),
                        })
                })
                .collect();
            let chosen = Chosen::List {
                entry: u32::try_from(i).unwrap_or(u32::MAX),
            };
            if let Ok(decision) = first_compatible(ask, &on, ending, false, chosen) {
                return Some(decision);
            }
        }
        None
    };
    if let Some(decision) = tries(&mut ask, true).or_else(|| tries(&mut ask, false)) {
        return Ok(decision);
    }
    // No entry can run it: the router chooses, and the Log says the list was passed.
    ask.model = None;
    ask.effort = None;
    cheapest(&ask, ending, avoid, Chosen::PastList)
}

/// The cheapest compatible driver, passing over the harnesses and models that failed on the task
/// while anything else fits.
fn cheapest(
    ask: &Ask,
    ending: Option<Ending>,
    avoid: &BTreeSet<HarnessModel>,
    chosen: Chosen,
) -> Result<Decision, Vec<Incompatible>> {
    let (candidates, no_level) = rules::candidates(ask);
    let fresh: Vec<_> = candidates
        .iter()
        .filter(|c| {
            !avoid.contains(&HarnessModel {
                harness: c.harness,
                model: c.model.clone(),
            })
        })
        .cloned()
        .collect();
    if fresh.len() < candidates.len()
        && let Ok(decision) = first_compatible(ask, &fresh, ending, no_level, chosen)
    {
        return Ok(decision);
    }
    first_compatible(ask, &candidates, ending, no_level, chosen)
}

/// The first of `candidates`, cheapest first, that every rule passes, or every reason none does.
fn first_compatible(
    ask: &Ask,
    candidates: &[Candidate],
    ending: Option<Ending>,
    no_level: bool,
    chosen: Chosen,
) -> Result<Decision, Vec<Incompatible>> {
    let mut why: [Vec<Incompatible>; RULES.len()] = Default::default();
    if no_level {
        why[0].push(Incompatible::NoEffortInRange);
    }
    for c in candidates {
        let Some((i, reason)) = RULES
            .iter()
            .enumerate()
            .find_map(|(i, rule)| rule(ask, c).err().map(|r| (i, r)))
        else {
            return Ok(Decision::Start {
                choice: Choice {
                    harness: c.harness,
                    model: c.model.clone(),
                    effort: c.effort,
                    machine: c.machine,
                    chosen,
                },
                ending,
            });
        };
        if !why[i].contains(&reason) {
            why[i].push(reason);
        }
    }
    let reasons: Vec<_> = why.into_iter().flatten().collect();
    if reasons.is_empty() {
        // No harness on this machine offers anything at all.
        return Err(vec![Incompatible::NothingAllowed]);
    }
    Err(reasons)
}
