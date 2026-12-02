//! Choose a compatible driver in task-list or tier order, then by price, keeping a warm driver
//! at the same priority.

use std::collections::BTreeSet;

use x100_core::capacity::Account;
use x100_core::driver::{
    BringUnder, Chosen, Incompatible, OverShare, Purpose, RetireReason, Unfit,
};
use x100_core::effort::Effort;
use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::harness::{HarnessModel, ModelChoice, ModelName, Tier};
use x100_core::id::{AgentId, DriverId, HarnessId, MachineId, TaskId};
use x100_core::ledger::Payer;
use x100_core::party::Party;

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
    /// It compacted since its last turn.
    pub compacted: bool,
}

/// Whose turn is being decided.
#[derive(Debug, Clone)]
pub struct Need {
    pub agent: AgentId,
    /// A parallel driver's task, if pinned to a task's items.
    pub task: Option<TaskId>,
    pub purpose: Purpose,
    pub warm: Option<Warm>,
    /// Harnesses and models whose drivers already failed on the agent's current task. A new
    /// driver avoids them while anything else is compatible, and falls back on them when nothing
    /// is, so the limit of three failures is what ends the attempts.
    pub avoid: BTreeSet<HarnessModel>,
    /// The agent's last driver ended mid-task, so its next turn carries on work in flight.
    pub in_flight: bool,
    /// What the builder's chat pick holds this turn to ([`crate::pick_for`]). It comes before
    /// the task's list and tier.
    pub pick: crate::Pick,
    /// The decision model's effort for an automatic choice.
    pub advisory_effort: Option<Effort>,
    /// The context window of a model whose driver was refused the agent's prompt as too long on
    /// this task. A model with a larger window is preferred over every other order, so the same
    /// prompt can fit; with none, the next driver is given a shorter prompt.
    pub wider_than: Option<u64>,
}

impl Need {
    pub(crate) fn task_in<'a>(&self, project: &'a ProjectState) -> Option<&'a TaskRecord> {
        let concurrency = project.agent(self.agent)?.max_concurrency;
        let current = project.current_task(self.agent).map(|t| t.task.id);
        project.task(x100_core::driver::acts_for(
            concurrency,
            self.task,
            current,
        )?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Give the turn to the agent's warm driver, compacting it first if it must.
    Reuse {
        driver: DriverId,
        compact: Option<Compact>,
    },
    /// Start this driver, after ending the agent's warm one if there is one.
    Start {
        choice: Choice,
        ending: Option<Ending>,
    },
}

/// Why a warm driver compacts before its agent's next turn. The turn is decided again once it
/// has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compact {
    /// A task it carried was accepted, and its context reached the daemon's
    /// `compact_at_context`.
    Accepted,
    /// Its context is past the daemon's `retire_at_context`.
    OverShare(OverShare),
}

/// A warm driver that must be retired before its agent's next driver starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ending {
    pub driver: DriverId,
    pub why: RetireReason,
    /// Its context is past the daemon's `retire_at_context`, and compacting cannot bring it
    /// under.
    pub over: Option<OverShare>,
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
    let rank = rank(world.project, need);
    let stops_at = rank.stops_at(world.daemon.settings());
    let task = need.task_in(world.project);
    let assignment = task
        .and_then(|task| match &task.state {
            x100_core::task::TaskState::Pending(assignment) => Some(assignment),
            s if s.worked_by().is_some() => s.assignment(),
            _ => None,
        })
        .filter(|a| a.assignee == need.agent);
    let needs = assignment.map_or(range.min(), |a| range.clamp(a.effort));
    let mut ask = Ask::new(*world, project, range, needs, payer, stops_at);
    ask.floor = crate::tier::floor(world, need.agent, need.purpose);
    ask.model.clone_from(&need.pick.model);
    ask.effort = need.pick.effort;
    ask.wider_than = need.wider_than;
    ask.manager = need.purpose == Purpose::Work && rank.role >= crate::rank::Role::Lead;
    let picked = need.pick.any();
    let list = assignment
        .filter(|_| !picked)
        .map_or(&[][..], |a| &a.models);
    let target = assignment
        .filter(|a| {
            !picked && need.purpose == Purpose::Work && matches!(a.delegator, Party::Agent(_))
        })
        .map(|a| {
            crate::tier::delegated(delegated_parent_tier(world, a), team.is_manager(need.agent))
        });
    // An agent held to a picked model keeps the decision model's advice on its effort when that
    // model offers the level; otherwise rule 1 chooses among the levels it does offer.
    if list.is_empty() && ask.effort.is_none() {
        ask.effort = need
            .advisory_effort
            .map(|e| range.clamp(e.max(needs)))
            .filter(|e| {
                ask.model
                    .as_ref()
                    .is_none_or(|model| rules::offers(world, model, *e))
            });
    }
    if ask.effort.is_none()
        && let Some(model) = &ask.model
    {
        ask.effort = rules::picked_model_effort(world, model, range, needs);
    }

    // The loop may still offer a warm driver that ended and already returned its room.
    let warm = need.warm.as_ref().and_then(|warm| {
        let rec = world.project.driver(warm.driver)?;
        rec.state.is_live().then_some((warm, rec))
    });
    let task = task.map(|t| t.task.id);
    let mut ending = None;
    let mut reuse = None;
    if let Some((warm, rec)) = warm {
        let d = &rec.driver;
        let harness = world.daemon.harness(d.harness);
        let offer = harness.and_then(|h| h.models.iter().find(|m| m.model == d.model));
        let candidate = Candidate {
            harness: d.harness,
            model: &d.model,
            tier: offer.map_or(Tier::Mid, |m| m.tier),
            effort: d.effort,
            price: None,
            machine: d.machine,
            login: None,
            account: harness.map(Account::of),
            holds_slot: true,
        };
        let kept = keep(&ask, &candidate, rec, warm, task, list.is_empty());
        let (why, over) = match kept {
            Ok(compact) => {
                reuse = Some(OptionToRun {
                    candidate,
                    warm: Some((warm.driver, compact)),
                });
                (RetireReason::Unfit(Unfit::PreferredModel), None)
            }
            Err(retired) => retired,
        };
        ending = Some(Ending {
            driver: warm.driver,
            why,
            over,
        });
        // A replacement can take the room this driver gives back.
        ask.occupancy
            .free(&slot(world.daemon, d.harness, d.machine));
    }
    let pick = picked.then_some(if need.pick.fixed {
        Chosen::Fixed
    } else {
        Chosen::Pick
    });
    let mut decision = allocate(ask, list, target, pick, reuse.as_ref(), &need.avoid)
        .map_err(|why| not_offered(world, need, why))?;
    if let Decision::Start {
        choice,
        ending: replaced,
    } = &mut decision
    {
        if let Some(ending) = &mut ending
            && ending.why == RetireReason::Unfit(Unfit::PreferredModel)
            && matches!(choice.chosen, Chosen::List { .. })
            && let Some(warm) = &reuse
            && !list
                .iter()
                .any(|e| e.is(warm.candidate.harness, warm.candidate.model))
        {
            ending.why = RetireReason::Unfit(Unfit::OffTheList);
        }
        *replaced = ending;
    }
    Ok(decision)
}

/// A picked model that no allowed harness offers leaves no candidate any rule could pass, which
/// the rules give as nothing being allowed or no level in range. Named as the pick it is, the
/// builder sees what to change.
fn not_offered(world: &World, need: &Need, why: Vec<Incompatible>) -> Vec<Incompatible> {
    let Some(model) = &need.pick.model else {
        return why;
    };
    let allowed = world.project.project().map(|p| &p.settings.allowed);
    let offered = world.daemon.harnesses().any(|h| {
        allowed.is_some_and(|a| a.contains(&h.id))
            && world.installed.harnesses.contains(&h.id)
            && h.models.iter().any(|m| m.model == *model)
    });
    if offered {
        return why;
    }
    vec![Incompatible::PickNotOffered(model.clone())]
}

/// Return the tier that was in force when an older assignment was delegated.
///
/// New assignments carry this directly. Older logs do not, but they still retain the delegator's
/// driver records, including ended drivers, so recover the most recent recorded work model before
/// using the deterministic Mid fallback. Looking only at live drivers would make a restart erase
/// a previously recorded Top parent and silently route its leaf at Small.
fn delegated_parent_tier(world: &World, assignment: &x100_core::task::Assignment) -> Tier {
    assignment
        .parent_tier
        .or_else(|| {
            let Party::Agent(parent) = assignment.delegator else {
                return None;
            };
            world
                .project
                .agent(parent)?
                .drivers
                .iter()
                .rev()
                .find_map(|id| {
                    let driver = world.project.driver(*id)?;
                    (driver.driver.purpose == Purpose::Work).then(|| {
                        world
                            .daemon
                            .model_tier(driver.driver.harness, &driver.driver.model)
                    })?
                })
        })
        .unwrap_or(Tier::Mid)
}

/// Whether the warm driver may take the next turn: rules 1 to 5 (it holds its room, and the
/// budget is the same for any driver), and, if the turn begins a task it has not carried, not
/// worn out by the daemon's thresholds. `Ok(Some(_))` if it must compact first. Compaction
/// waits for the next turn, so a driver never needed again is not paid to compact.
///
/// No turn starts on a driver whose context is past the daemon's `retire_at_context`, whoever
/// its agent is and whether or not it is mid-task. It compacts, and once it has, the turn is
/// decided again; one whose harness cannot compact, or still past the share after compacting,
/// is retired for a new driver. Below the share, one whose task was accepted compacts once its
/// context reaches `compact_at_context`, and is retired if its harness cannot.
fn keep(
    ask: &Ask,
    c: &Candidate,
    rec: &x100_core::fold::DriverRecord,
    warm: &Warm,
    task: Option<TaskId>,
    automatic: bool,
) -> Result<Option<Compact>, (RetireReason, Option<OverShare>)> {
    let retired = |why| Err((why, None));
    if ask.model.as_ref().is_some_and(|wanted| c.model != wanted) {
        return retired(RetireReason::Unfit(Unfit::NotPicked));
    }
    if !ask.range.contains(c.effort) && ask.effort != Some(c.effort) {
        return retired(RetireReason::Unfit(Unfit::RangeNarrowed));
    }
    if automatic && rules::effort(ask, c).is_err() {
        return retired(RetireReason::Unfit(Unfit::EffortChanged));
    }
    unfit(ask, c).map_err(|why| (why, None))?;
    let new_task = task.is_none_or(|t| !warm.carried.contains(&t));
    if let Some(reason) = worn(&ask.world, rec, warm).filter(|_| new_task) {
        return retired(reason);
    }
    let compacts = ask
        .world
        .daemon
        .harness(c.harness)
        .is_some_and(|h| h.support.compaction);
    let share = ask.world.daemon.settings().retire_at_context;
    if let Some(fill) = rec.context.filter(|fill| fill.past(share)) {
        let then = match (compacts, warm.compacted) {
            (false, _) => BringUnder::CannotCompact,
            (true, true) => BringUnder::StillOver,
            (true, false) => BringUnder::Compact,
        };
        let over = OverShare { fill, share, then };
        return match then {
            BringUnder::Compact => Ok(Some(Compact::OverShare(over))),
            _ => Err((RetireReason::ContextFull, Some(over))),
        };
    }
    if !warm.accepted || !should_compact(&ask.world, rec) {
        return Ok(None);
    }
    if compacts {
        Ok(Some(Compact::Accepted))
    } else {
        retired(RetireReason::CannotCompact)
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

#[derive(Clone)]
struct OptionToRun<'a> {
    candidate: Candidate<'a>,
    warm: Option<(DriverId, Option<Compact>)>,
}

fn allocate(
    mut ask: Ask,
    list: &[ModelChoice],
    target: Option<Tier>,
    pick: Option<Chosen>,
    warm: Option<&OptionToRun>,
    avoid: &BTreeSet<HarnessModel>,
) -> Result<Decision, Vec<Incompatible>> {
    if let Some(warm) = warm
        && rules::effort(&ask, &warm.candidate).is_ok()
    {
        // An otherwise usable warm driver has its room. When a budget or round stops it,
        // the room or login caps on cold candidates cannot be what the agent is waiting for.
        ask.budget().map_err(|why| vec![why])?;
        if list.is_empty()
            && target.is_none()
            && let Some((driver, compact)) = warm.warm
            && !avoid.contains(&warm.candidate.of())
        {
            return Ok(Decision::Reuse { driver, compact });
        }
    }
    for (i, entry) in list.iter().enumerate() {
        if !ask.range.contains(entry.effort) {
            continue;
        }
        ask.model = Some(entry.model.clone());
        ask.effort = Some(entry.effort);
        let chosen = Chosen::List {
            entry: u32::try_from(i).unwrap_or(u32::MAX),
        };
        let (mut options, no_level) = options(&ask, warm, None);
        options.retain(|o| entry.is(o.candidate.harness, o.candidate.model));
        if let Ok(decision) = first_compatible(&ask, &options, no_level, avoid, |_| chosen) {
            return Ok(decision);
        }
    }
    if !list.is_empty() {
        ask.model = None;
        ask.effort = None;
    }
    let (options, no_level) = options(&ask, warm, target);
    let chosen = |actual| match (target, pick) {
        (Some(target), _) => Chosen::Delegated {
            target,
            actual,
            past_list: !list.is_empty(),
        },
        (None, Some(pick)) => pick,
        (None, None) if !list.is_empty() => Chosen::PastList,
        (None, None) => Chosen::Router,
    };
    let first = first_compatible(&ask, &options, no_level, avoid, chosen);
    if !avoid.is_empty() && first.is_err() {
        return first_compatible(&ask, &options, no_level, &BTreeSet::new(), chosen);
    }
    first
}

fn options<'a>(
    ask: &Ask<'a>,
    warm: Option<&OptionToRun<'a>>,
    target: Option<Tier>,
) -> (Vec<OptionToRun<'a>>, bool) {
    let (candidates, no_level) = rules::candidates(ask);
    let warm = warm.filter(|o| {
        ask.model
            .as_ref()
            .is_none_or(|model| o.candidate.model == model)
    });
    let mut options: Vec<_> = warm
        .into_iter()
        .cloned()
        .chain(candidates.into_iter().map(|candidate| OptionToRun {
            candidate,
            warm: None,
        }))
        .collect();
    // An entry can match more than one harness. A warm match already holds its room.
    options.sort_by(|a, b| {
        let narrow = |c: &Candidate| {
            ask.wider_than
                .map(|window| rules::context_window(ask, c).is_none_or(|w| w <= window))
        };
        let tier = |c: &Candidate| target.map(|t| crate::tier::preference(t, c.tier));
        narrow(&a.candidate)
            .cmp(&narrow(&b.candidate))
            .then_with(|| tier(&a.candidate).cmp(&tier(&b.candidate)))
            .then_with(|| b.candidate.holds_slot.cmp(&a.candidate.holds_slot))
            .then_with(|| a.candidate.cost_key().cmp(&b.candidate.cost_key()))
    });
    (options, no_level)
}

/// The first option that every rule passes, or every reason none does.
fn first_compatible(
    ask: &Ask,
    options: &[OptionToRun],
    no_level: bool,
    avoid: &BTreeSet<HarnessModel>,
    chosen: impl Fn(Tier) -> Chosen,
) -> Result<Decision, Vec<Incompatible>> {
    let mut why: [Vec<Incompatible>; RULES.len()] = Default::default();
    if no_level {
        why[0].push(Incompatible::NoEffortInRange);
    }
    for option in options {
        let c = &option.candidate;
        if !avoid.is_empty() && avoid.contains(&c.of()) {
            continue;
        }
        let Some((i, reason)) = RULES
            .iter()
            .enumerate()
            .find_map(|(i, rule)| rule(ask, c).err().map(|r| (i, r)))
        else {
            if let Some((driver, compact)) = option.warm {
                return Ok(Decision::Reuse { driver, compact });
            }
            return Ok(Decision::Start {
                choice: Choice {
                    harness: c.harness,
                    model: c.model.clone(),
                    effort: c.effort,
                    machine: c.machine,
                    chosen: chosen(c.tier),
                },
                ending: None,
            });
        };
        if !why[i].contains(&reason) {
            why[i].push(reason);
        }
    }
    let reasons: Vec<_> = why.into_iter().flatten().collect();
    if reasons.is_empty() {
        return Err(vec![Incompatible::NothingAllowed]);
    }
    Err(reasons)
}
