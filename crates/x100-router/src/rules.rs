//! The seven rules of "Finding a driver", as one table, and the order that makes "cheapest" mean
//! one thing.
//!
//! A driver is compatible with an agent's work when every rule passes it:
//!
//! | # | Rule | Excluded as |
//! |---|---|---|
//! | 1 | Its effort is inside the agent's range and at least what the task needs, clamped into it | `NoEffortInRange` |
//! | 2 | The builder allows its harness in the project | `NothingAllowed` |
//! | 3 | Its harness is not blocked, or the daemon lets it start as the harness's due try | `HarnessBlocked` |
//! | 4 | Its harness and model are not cooling off | `CoolingOff` |
//! | 5 | Every usage window of the account it runs on that covers its model is below where this work stops, by its [`crate::Rank`] | `Allowance` |
//! | 6 | Its machine is under its cap on live drivers and above its floors of free memory and disk, with the project's build room for it and each of the project's live drivers, and a terminal driver's login under its cap, with a worker's leaving a slot for each chief and lead without a driver | `MachineFull`, `MemoryLow`, `DiskLow`, `BuildRoom`, `LoginFull`, `LoginKeptForManagers` |
//! | 7 | The budget that pays for it, the project's total and the objective's round admit another turn | `Budget`, `RoundOver` |
//!
//! The chief's tier floor ([`crate::floor`]) is not one of them: it chooses which models are
//! candidates for the chief's new drivers before the rules are asked, and gives no reason.
//!
//! Cheapest compares a blended list price: what a reference turn of three input tokens to every
//! output token costs at the model's base rates for that effort level. Ties go to the lower effort,
//! then the harness id, then the newest model of that harness (see [`model_version`]), the model
//! name and the machine id, so the same state always gives the same driver.

use std::cmp::Reverse;

use x100_core::capacity::Account;
use x100_core::driver::{Incompatible, Purpose};
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{Project, ProjectState};
use x100_core::harness::{HarnessModel, Login, ModelName, ModelOffer, Tier};
use x100_core::id::{AgentId, HarnessId, MachineId};
use x100_core::ledger::{Budgets, Payer, Spend};
use x100_core::money::{Percent, Price};
use x100_core::sandbox::disk_needed;

use crate::world::{Occupancy, World};

/// A driver that could run the agent's work: a new one, or its warm one.
#[derive(Debug, Clone)]
pub(crate) struct Candidate<'a> {
    pub harness: HarnessId,
    pub model: &'a ModelName,
    pub tier: Tier,
    pub effort: Effort,
    pub price: Option<&'a Price>,
    pub machine: MachineId,
    pub login: Option<&'a Login>,
    /// Whose usage windows it draws on. `None` for a harness the daemon's log no longer has.
    pub account: Option<Account>,
    /// A warm driver already holds its room on the machine.
    pub holds_slot: bool,
}

impl Candidate<'_> {
    pub fn of(&self) -> HarnessModel {
        HarnessModel {
            harness: self.harness,
            model: self.model.clone(),
        }
    }

    /// The order "cheapest" sorts by. A real price comes first, so newness only breaks a tie in
    /// it: discovery gives every model of a tier the same inferred price, and the name alone would
    /// send each worker to the oldest one. Newness comes after the harness because version
    /// numbers compare only within one provider's ids: gpt-6 is not newer than claude-sonnet-5-5.
    pub fn cost_key(
        &self,
    ) -> (
        u128,
        Effort,
        HarnessId,
        Reverse<Vec<u64>>,
        &ModelName,
        MachineId,
    ) {
        let price = self.price.map_or(u128::MAX, blended);
        (
            price,
            self.effort,
            self.harness,
            Reverse(model_version(&self.model.0)),
            self.model,
            self.machine,
        )
    }
}

/// The numeric groups of a model id, in order, which compare as a version: `claude-sonnet-5-5` is
/// `[5, 5]`, which is above `claude-sonnet-5` (`[5]`) and `claude-sonnet-4-6` (`[4, 6]`), and
/// `gpt-6.2-sol` is `[6, 2]`. No provider's ids need a table: every one puts its release number in
/// the id and counts upward. An id with no number is `[]`, below every numbered one.
pub(crate) fn model_version(id: &str) -> Vec<u64> {
    id.split(|c: char| !c.is_ascii_digit())
        .filter(|group| !group.is_empty())
        .map(|group| group.parse().unwrap_or(u64::MAX))
        .collect()
}

/// The blended list price of a level, in micro-dollars per four million tokens: three million
/// input and one million output at its base rates.
pub(crate) fn blended(price: &Price) -> u128 {
    3 * u128::from(price.rates.input.micros()) + u128::from(price.rates.output.micros())
}

/// What the builder's chat pick holds an agent's turn to: the model and the effort, each `None`
/// where the router chooses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
    /// The model is the chat pick's, which every agent runs on while subagents are fixed to it.
    /// The agent keeps its own effort, and its task's list of models and tier no longer apply.
    pub fixed: bool,
}

impl Pick {
    /// Whether the builder chose anything for this turn, so the task's list and tier stand aside.
    pub fn any(&self) -> bool {
        self.model.is_some() || self.effort.is_some()
    }
}

/// What the builder's chat pick, which the project keeps until the builder picks something else
/// or Auto, holds `agent`'s work to. The chief runs on the whole pick. While subagents are fixed
/// to it, every other agent, and every lab driver, runs on its model alone: each keeps its own
/// effort, since the range and the task's effort are what its delegator set for the work.
pub fn pick_for(project: &ProjectState, agent: AgentId, purpose: Purpose) -> Pick {
    let Some(p) = project.project() else {
        return Pick::default();
    };
    let Some(pick) = &p.chat_pick else {
        return Pick::default();
    };
    if agent == p.ceo && purpose == Purpose::Work {
        return Pick {
            model: pick.model.clone(),
            effort: pick.effort,
            fixed: false,
        };
    }
    match pick.fixed_model() {
        Some(model) => Pick {
            model: Some(model.clone()),
            effort: None,
            fixed: true,
        },
        None => Pick::default(),
    }
}

/// The levels the project's allowed harnesses offer `model` at, lowest first.
fn levels_of(world: &World, model: &ModelName) -> Vec<Effort> {
    let allowed = world.project.project().map(|p| &p.settings.allowed);
    let mut levels: Vec<Effort> = world
        .daemon
        .harnesses()
        .filter(|h| allowed.is_some_and(|a| a.contains(&h.id)))
        .flat_map(|h| h.models.iter().filter(|m| m.model == *model))
        .flat_map(|m| m.levels.iter().map(|(e, _)| *e))
        .collect();
    levels.sort();
    levels.dedup();
    levels
}

/// Whether an allowed harness offers `model` at `effort`.
pub(crate) fn offers(world: &World, model: &ModelName, effort: Effort) -> bool {
    levels_of(world, model).contains(&effort)
}

/// The effort a turn held to a picked model runs at when the pick names no effort and the model
/// offers no level the agent's range admits for its task: the least level that meets the task,
/// or the model's highest. `None` when the agent's own effort rules can be met. A model is often
/// offered at one level only, as Claude Code's Haiku is, and a run held to it must not wait on
/// a range set for other models.
pub(crate) fn picked_model_effort(
    world: &World,
    model: &ModelName,
    range: EffortRange,
    needs: Effort,
) -> Option<Effort> {
    let levels = levels_of(world, model);
    if levels.iter().any(|l| range.admits(*l, needs)) {
        return None;
    }
    let needs = range.clamp(needs);
    levels
        .iter()
        .copied()
        .find(|l| *l >= needs)
        .or_else(|| levels.last().copied())
}

/// The effort `agent`'s next turn needs: its current task's, which the delegator set and the
/// daemon clamped into its range, or the bottom of its range when it has no task.
pub fn needs(project: &ProjectState, agent: AgentId, range: EffortRange) -> Effort {
    project
        .current_task(agent)
        .and_then(|t| t.state.assignment())
        .map_or(range.min(), |a| range.clamp(a.effort))
}

/// The question every rule answers: may this agent's next turn run on this candidate?
pub(crate) struct Ask<'a> {
    pub world: World<'a>,
    pub project: &'a Project,
    pub range: EffortRange,
    pub needs: Effort,
    pub payer: Payer,
    pub budgets: Budgets,
    pub spend: Spend,
    pub occupancy: Occupancy,
    /// Where a usage window stops this work from starting.
    pub stops_at: Percent,
    /// The least tier a new driver may run on: the chief's, from its rating ([`crate::floor`]).
    pub floor: Option<Tier>,
    /// Optional explicit model requested by the builder for this turn (`None` = Auto).
    pub model: Option<ModelName>,
    /// Optional explicit effort requested by the builder for this turn (`None` = Auto).
    pub effort: Option<Effort>,
    /// Prefer models whose context window is larger than this ([`crate::Need::wider_than`]).
    pub wider_than: Option<u64>,
    /// The chief's or a lead's own work, which may take the slots a login keeps for managers.
    pub manager: bool,
}

impl<'a> Ask<'a> {
    pub fn new(
        world: World<'a>,
        project: &'a Project,
        range: EffortRange,
        needs: Effort,
        payer: Payer,
        stops_at: Percent,
    ) -> Self {
        let view = world.project.budget();
        let spend = view.map(|v| Spend {
            project: v.project.spent,
            lab: v.lab.spent,
            leads: v.leads.iter().map(|(id, l)| (*id, l.spent)).collect(),
        });
        Ask {
            world,
            project,
            range,
            needs,
            payer,
            budgets: Budgets::in_force(&project.settings, &project.team),
            spend: spend.unwrap_or_default(),
            occupancy: world.occupancy.clone(),
            stops_at,
            floor: None,
            model: None,
            effort: None,
            wider_than: None,
            manager: false,
        }
    }

    /// Rule 7 alone, which does not depend on the driver. A round of the objective that has
    /// ended, or spent its budget, stops every turn until the next round opens, whoever pays.
    pub fn budget(&self) -> Result<(), Incompatible> {
        self.budgets
            .admits(&self.spend, self.payer)
            .map_err(Incompatible::Budget)?;
        match self.world.project.round_stops() {
            Some(round) => Err(Incompatible::RoundOver(round)),
            None => Ok(()),
        }
    }
}

/// The context window of the candidate's model, as its harness offers it.
pub(crate) fn context_window(ask: &Ask, c: &Candidate) -> Option<u64> {
    ask.world
        .daemon
        .harness(c.harness)?
        .models
        .iter()
        .find(|m| m.model == *c.model)
        .map(|m| m.context_window)
}

pub(crate) type Rule = fn(&Ask, &Candidate) -> Result<(), Incompatible>;

/// The rules in the order the documents list them. A candidate's first failure is why it was
/// excluded.
pub(crate) const RULES: [Rule; 7] = [
    effort, allowed, blocked, cool_off, allowance, machine, budget,
];

pub(crate) fn effort(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    if let Some(wanted) = ask.effort {
        if c.effort == wanted {
            Ok(())
        } else {
            Err(Incompatible::NoEffortInRange)
        }
    } else if ask.range.admits(c.effort, ask.needs) {
        Ok(())
    } else {
        Err(Incompatible::NoEffortInRange)
    }
}

pub(crate) fn allowed(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    if ask.project.settings.allowed.contains(&c.harness) {
        Ok(())
    } else {
        Err(Incompatible::NothingAllowed)
    }
}

/// A blocked harness is kept out, except for the one driver the daemon lets start on it when its
/// next try is due: every driver of it would fail the same way until something changes, which
/// only a try shows.
pub(crate) fn blocked(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    match ask.world.daemon.is_blocked(c.harness) {
        Some(_) if !ask.world.occupancy.on_trial(c.harness) => {
            Err(Incompatible::HarnessBlocked(c.harness))
        }
        _ => Ok(()),
    }
}

pub(crate) fn cool_off(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    let of = c.of();
    match ask.world.daemon.cooling_off(&of) {
        Some(_) => Err(Incompatible::CoolingOff(of)),
        None => Ok(()),
    }
}

/// The window that holds this work back, if any: of those that cover its model and are at or
/// past where it stops, the one that resets last, since the work waits for all of them.
pub(crate) fn allowance(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    let Some(account) = &c.account else {
        return Ok(());
    };
    let now = ask.world.now;
    let fallback = ask.world.daemon.settings().limit_fallback;
    let held = ask
        .world
        .daemon
        .windows(account)
        .iter()
        .filter(|w| w.window.covers(c.model))
        .filter(|w| w.used_at(now, fallback) >= ask.stops_at)
        .max_by_key(|w| w.clears_at(fallback));
    match held {
        Some(w) => Err(Incompatible::Allowance {
            account: account.clone(),
            window: w.window.name.clone(),
            used: w.used_at(now, fallback),
            stops_at: ask.stops_at,
            resets_at: Some(w.clears_at(fallback)),
        }),
        None => Ok(()),
    }
}

pub(crate) fn machine(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    if c.holds_slot {
        return Ok(());
    }
    let daemon = ask.world.daemon;
    let cap = daemon
        .machines()
        .find(|m| m.id == c.machine)
        .map_or(0, |m| m.cap);
    if ask.occupancy.on_machine(c.machine) >= cap {
        return Err(Incompatible::MachineFull { machine: c.machine });
    }
    let settings = daemon.settings();
    if let Some(room) = ask.world.room {
        if room.memory_free < settings.memory_floor {
            return Err(Incompatible::MemoryLow {
                free: room.memory_free,
                floor: settings.memory_floor,
            });
        }
        if room.disk_free < settings.disk_floor {
            return Err(Incompatible::DiskLow {
                free: room.disk_free,
                floor: settings.disk_floor,
            });
        }
        // Each live driver of the project may be building, and its build has not yet written all
        // it will: the floor alone would let N builds start on room for one.
        if let Some(room_each) = ask.project.settings.sandbox.build_room {
            let live = ask.world.project.live_drivers().count() as u32;
            let needed = disk_needed(settings.disk_floor, Some(room_each), live);
            if room.disk_free < needed {
                return Err(Incompatible::BuildRoom {
                    free: room.disk_free,
                    needed,
                    builds: live + 1,
                });
            }
        }
    }
    let Some(login) = c.login else {
        return Ok(());
    };
    let cap = daemon.settings().terminal_drivers_per_login;
    let live = ask.occupancy.on_login(login);
    if live >= cap {
        return Err(Incompatible::LoginFull {
            login: login.clone(),
        });
    }
    // At most all but one slot is kept, so a team with as many managers as the cap still gets
    // worker work done; past that, a manager waits for a warm driver to be retired.
    let kept = ask.occupancy.kept_on(login).min(cap.saturating_sub(1));
    if !ask.manager && live + kept >= cap {
        return Err(Incompatible::LoginKeptForManagers {
            login: login.clone(),
        });
    }
    Ok(())
}

pub(crate) fn budget(ask: &Ask, _: &Candidate) -> Result<(), Incompatible> {
    ask.budget()
}

/// Every new driver this daemon could start: each level of each model of each harness it can
/// start, on its machine, of a model at or above the tier floor. A model none of whose levels
/// passes rule 1 is left out and named by rule 1's reason, the `bool`. One below the floor is
/// left out unnamed: the floor holds only while a model at or above it is allowed, and that
/// model's reasons say why the agent waits.
pub(crate) fn candidates<'a>(ask: &Ask<'a>) -> (Vec<Candidate<'a>>, bool) {
    let world = ask.world;
    let installed = world.installed;
    let mut out = Vec::new();
    let mut no_level = false;
    let on_machine = world.daemon.machines().any(|m| m.id == installed.machine);
    let harnesses = world
        .daemon
        .harnesses()
        .filter(|h| on_machine && installed.harnesses.contains(&h.id));
    for h in harnesses {
        let account = Account::of(h);
        for offer in h.models.iter().filter(|m| match &ask.model {
            Some(wanted) => m.model == *wanted,
            None => ask.floor.is_none_or(|f| m.tier >= f),
        }) {
            let before = out.len();
            out.extend(levels(ask, h.id, h.login.as_ref(), &account, offer));
            no_level |= out.len() == before;
        }
    }
    (out, no_level)
}

fn levels<'a>(
    ask: &Ask<'a>,
    harness: HarnessId,
    login: Option<&'a Login>,
    account: &Account,
    offer: &'a ModelOffer,
) -> Vec<Candidate<'a>> {
    let installed = ask.world.installed;
    offer
        .levels
        .iter()
        .map(|(effort, price)| Candidate {
            harness,
            model: &offer.model,
            tier: offer.tier,
            effort: *effort,
            price: Some(price),
            machine: installed.machine,
            login,
            account: Some(account.clone()),
            holds_slot: false,
        })
        .filter(|c| effort(ask, c).is_ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::model_version;

    #[test]
    fn a_model_id_reads_as_the_numbers_in_it() {
        assert_eq!(model_version("claude-sonnet-5-5"), [5, 5]);
        assert_eq!(model_version("claude-sonnet-5"), [5]);
        assert_eq!(model_version("claude-sonnet-4-6"), [4, 6]);
        assert_eq!(model_version("gpt-6.2-sol"), [6, 2]);
        assert_eq!(model_version("claude-haiku-4-5-20251001"), [4, 5, 20251001]);
        assert_eq!(model_version("small"), Vec::<u64>::new());
    }

    #[test]
    fn newer_versions_compare_higher() {
        let order = [
            "claude-sonnet-5-5",
            "claude-sonnet-5",
            "claude-sonnet-4-6",
            "claude-sonnet",
        ];
        for pair in order.windows(2) {
            assert!(
                model_version(pair[0]) > model_version(pair[1]),
                "{} should be newer than {}",
                pair[0],
                pair[1]
            );
        }
        assert!(model_version("gpt-6.2-sol") > model_version("gpt-6-sol"));
        assert!(model_version("gpt-6-sol") > model_version("gpt-5.9-sol"));
        // A number too long for u64 saturates, not wraps.
        assert_eq!(model_version("m-99999999999999999999999"), [u64::MAX]);
    }
}
