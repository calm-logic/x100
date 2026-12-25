use std::collections::BTreeSet;

use x100_core::capacity::Account;
use x100_core::effort::Effort;
use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::harness::{HarnessModel, ModelChoice, ModelName, Tier};
use x100_core::id::{AgentId, HarnessId, MachineId, TaskId};
use x100_core::party::Party;
use x100_core::run::{
    BringUnder, Chosen, Incompatible, Lease, OverShare, RetireReason, RunPurpose, Unfit,
};
use x100_core::task::Assignment;

use crate::rank::rank;
use crate::rules::{self, Ask, Candidate, RULES};
use crate::upkeep::worn;
use crate::world::{World, slot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
    pub machine: MachineId,
    pub chosen: Chosen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warm {
    pub lease: Lease,
    pub carried: BTreeSet<TaskId>,
    pub accepted: bool,
    pub compacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resumes {
    pub harness: HarnessId,
    pub model: ModelName,
    pub machine: MachineId,
}

impl Resumes {
    pub(crate) fn by(&self, c: &Candidate) -> bool {
        self.harness == c.harness && &self.model == c.model && self.machine == c.machine
    }
}

#[derive(Debug, Clone)]
pub struct Need {
    pub agent: AgentId,
    pub task: Option<TaskId>,
    pub purpose: RunPurpose,
    pub warm: Option<Warm>,
    pub avoid: BTreeSet<HarnessModel>,
    pub in_flight: bool,
    pub pick: crate::Pick,
    pub advisory_effort: Option<Effort>,
    pub wider_than: Option<u64>,
    pub resumes: Option<Resumes>,
}

impl Need {
    pub(crate) fn task_in<'a>(&self, project: &'a ProjectState) -> Option<&'a TaskRecord> {
        let current = project.current_task(self.agent).map(|t| t.task.id);
        project.task(x100_core::run::acts_for(self.task, current)?)
    }

    fn finished_with_a_list<'a>(&self, project: &'a ProjectState) -> Option<&'a Assignment> {
        if self.purpose != RunPurpose::Work || self.pick.model.is_some() {
            return None;
        }
        project
            .last_assignment(self.agent)
            .filter(|a| !a.models.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Reuse {
        lease: Lease,
        compact: Option<Compact>,
    },
    Start {
        choice: Choice,
        ending: Option<Ending>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compact {
    Accepted,
    OverShare(OverShare),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ending {
    pub lease: Lease,
    pub why: RetireReason,
    pub over: Option<OverShare>,
}

pub fn choose(world: &World, need: &Need) -> Result<Decision, Vec<Incompatible>> {
    let project = world
        .project
        .project()
        .ok_or_else(|| vec![Incompatible::NothingAllowed])?;
    let range = project.settings.effort;
    let rank = rank(world.project, need);
    let stops_at = rank.stops_at(world.daemon.settings());
    let task = need.task_in(world.project);
    let reviewed = task
        .and_then(|t| t.state.assignment())
        .filter(|_| need.purpose == RunPurpose::Review);
    let assignment = task
        .and_then(|task| match &task.state {
            x100_core::task::TaskState::Pending(assignment) => Some(assignment),
            s if s.worked_by().is_some() => s.assignment(),
            _ => None,
        })
        .filter(|a| a.assignee == need.agent)
        .or(reviewed)
        .or_else(|| need.finished_with_a_list(world.project));
    let needs = rules::minimum_effort(assignment, range);
    let mut ask = Ask::new(
        *world,
        project,
        range,
        needs,
        stops_at,
        world
            .project
            .image_assignment(need.agent, need.task, need.purpose),
    );
    let list = assignment
        .filter(|_| reviewed.is_none())
        .map_or(&[][..], |a| &a.models);
    let picked = ask
        .apply_pick(
            need.agent,
            &need.pick,
            !list.is_empty(),
            need.advisory_effort,
        )
        .map_err(|why| vec![why])?;
    ask.wider_than = need.wider_than;
    ask.resumes.clone_from(&need.resumes);
    ask.delegates = matches!(need.purpose, RunPurpose::Work | RunPurpose::Lead)
        && rank.role >= crate::rank::Role::Delegator;
    let list = if picked { &[][..] } else { list };
    let target = assignment
        .filter(|_| !picked)
        .and_then(|a| match (a.delegator, need.purpose) {
            (Party::Agent(_), RunPurpose::Review) => Some(a.parent_tier.unwrap_or(Tier::Mid)),
            (Party::Agent(_), RunPurpose::Work | RunPurpose::Lead) => {
                Some(crate::tier::child_tier(a.parent_tier.unwrap_or(Tier::Mid)))
            }
            (Party::Builder, RunPurpose::Review) => tier_of(world, a.assignee),
            (Party::Builder, RunPurpose::Work | RunPurpose::Lead) => None,
        });
    let warm = need.warm.as_ref().and_then(|warm| {
        let rec = world.project.lease(warm.lease)?;
        rec.state.is_live().then_some((warm, rec))
    });
    let task = task.map(|t| t.task.id);
    let mut ending = None;
    let mut reuse = None;
    if let Some((warm, rec)) = warm {
        let d = &rec.grant;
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
                    warm: Some((warm.lease, compact)),
                });
                (RetireReason::Unfit(Unfit::PreferredModel), None)
            }
            Err(retired) => retired,
        };
        ending = Some(Ending {
            lease: warm.lease,
            why,
            over,
        });
        ask.occupancy
            .free(&slot(world.daemon, d.harness, d.machine));
    }
    let pick = picked.then_some(if need.pick.fixed {
        Chosen::Fixed
    } else {
        Chosen::Pick
    });
    let model = need.pick.model.as_ref().filter(|_| picked);
    let mut decision = allocate(&mut ask, list, target, pick, reuse.as_ref(), &need.avoid)
        .map_err(|why| not_offered(&ask, model, why))?;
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

fn tier_of(world: &World, agent: AgentId) -> Option<Tier> {
    let last = world.project.agent(agent)?.leases.last()?;
    let grant = &world.project.lease(*last)?.grant;
    world.daemon.model_tier(grant.harness, &grant.model)
}

fn not_offered(ask: &Ask, model: Option<&ModelName>, why: Vec<Incompatible>) -> Vec<Incompatible> {
    let Some(model) = model else {
        return why;
    };
    let offered = ask.world.daemon.harnesses().any(|h| {
        ask.project.settings.allowed.contains(&h.id)
            && ask.suitable(h)
            && ask.world.installed.harnesses.contains(&h.id)
            && h.models.iter().any(|m| m.model == *model)
    });
    if offered {
        return why;
    }
    vec![Incompatible::PickNotOffered(model.clone())]
}

fn keep(
    ask: &Ask,
    c: &Candidate,
    rec: &x100_core::fold::LeaseRecord,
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

fn should_compact(world: &World, rec: &x100_core::fold::LeaseRecord) -> bool {
    let share = world.daemon.settings().compact_at_context.value();
    if share == 0 {
        return true;
    }
    rec.context.is_some_and(|fill| {
        fill.window > 0
            && u128::from(fill.used) * 100 >= u128::from(fill.window) * u128::from(share)
    })
}

pub(crate) fn unfit(ask: &Ask, c: &Candidate) -> Result<(), RetireReason> {
    rules::allowed(ask, c).map_err(|_| RetireReason::Unfit(Unfit::Disallowed))?;
    rules::blocked(ask, c).map_err(|_| RetireReason::Unfit(Unfit::HarnessBlocked))?;
    rules::cool_off(ask, c).map_err(|_| RetireReason::Unfit(Unfit::CoolingOff))?;
    rules::allowance(ask, c).map_err(|_| RetireReason::Unfit(Unfit::Allowance))
}

#[derive(Clone)]
struct OptionToRun<'a> {
    candidate: Candidate<'a>,
    warm: Option<(Lease, Option<Compact>)>,
}

fn allocate(
    ask: &mut Ask,
    list: &[ModelChoice],
    target: Option<Tier>,
    pick: Option<Chosen>,
    warm: Option<&OptionToRun>,
    avoid: &BTreeSet<HarnessModel>,
) -> Result<Decision, Vec<Incompatible>> {
    if let Some(warm) = warm
        && rules::effort(ask, &warm.candidate).is_ok()
    {
        ask.budget().map_err(|why| vec![why])?;
        if list.is_empty()
            && target.is_none()
            && let Some((lease, compact)) = warm.warm
            && !avoid.contains(&warm.candidate.of())
        {
            return Ok(Decision::Reuse { lease, compact });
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
        let (mut options, no_level) = options(ask, warm, None);
        options.retain(|o| entry.is(o.candidate.harness, o.candidate.model));
        if let Ok(decision) = first_compatible(ask, &options, no_level, avoid, |_| chosen) {
            return Ok(decision);
        }
    }
    if !list.is_empty() {
        ask.model = None;
        ask.effort = None;
    }
    let (options, no_level) = options(ask, warm, target);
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
    let first = first_compatible(ask, &options, no_level, avoid, chosen);
    if !avoid.is_empty() && first.is_err() {
        return first_compatible(ask, &options, no_level, &BTreeSet::new(), chosen);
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
    options.sort_by(|a, b| {
        let narrow = |c: &Candidate| {
            ask.wider_than
                .map(|window| rules::context_window(ask, c).is_none_or(|w| w <= window))
        };
        let tier = |c: &Candidate| target.map(|t| crate::tier::preference(t, c.tier));
        let resumes = |c: &Candidate| ask.resumes.as_ref().is_some_and(|r| r.by(c));
        narrow(&a.candidate)
            .cmp(&narrow(&b.candidate))
            .then_with(|| resumes(&b.candidate).cmp(&resumes(&a.candidate)))
            .then_with(|| tier(&a.candidate).cmp(&tier(&b.candidate)))
            .then_with(|| b.candidate.holds_slot.cmp(&a.candidate.holds_slot))
            .then_with(|| a.candidate.cost_key().cmp(&b.candidate.cost_key()))
    });
    (options, no_level)
}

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
            if let Some((lease, compact)) = option.warm {
                return Ok(Decision::Reuse { lease, compact });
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
