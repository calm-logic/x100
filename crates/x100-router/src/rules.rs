//! The seven rules of "Finding a driver", as one table, and the order that makes "cheapest" mean
//! one thing.
//!
//! A driver is compatible with an agent's work when every rule passes it:
//!
//! | # | Rule | Excluded as |
//! |---|---|---|
//! | 1 | Its effort is inside the agent's range and at least what the task needs, clamped into it | `NoEffortInRange` |
//! | 2 | The builder allows its harness in the project | `NothingAllowed` |
//! | 3 | Its harness is not blocked for a reason only the builder can fix | `HarnessBlocked` |
//! | 4 | Its harness and model are not cooling off | `CoolingOff` |
//! | 5 | Every usage window of the account it runs on that covers its model is below where this work stops, by its [`crate::Rank`] | `Allowance` |
//! | 6 | Its machine is under its cap on live drivers and above its floors of free memory and disk, with the project's build room for it and each of the project's live drivers, and a terminal driver's login under its cap | `MachineFull`, `MemoryLow`, `DiskLow`, `BuildRoom`, `LoginFull` |
//! | 7 | The budget that pays for it, the project's total and the objective's round admit another turn | `Budget`, `RoundOver` |
//!
//! The chief's tier floor ([`crate::floor`]) is not one of them: it chooses which models are
//! candidates for the chief's new drivers before the rules are asked, and gives no reason.
//!
//! Cheapest compares a blended list price: what a reference turn of three input tokens to every
//! output token costs at the model's base rates for that effort level. Ties go to the lower effort,
//! then the harness id, the model name and the machine id, so the same state always gives the same
//! driver.

use x100_core::capacity::Account;
use x100_core::driver::Incompatible;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{Project, ProjectState};
use x100_core::harness::{DriverPin, HarnessModel, Login, ModelName, ModelOffer, Tier};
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
    fn of(&self) -> HarnessModel {
        HarnessModel {
            harness: self.harness,
            model: self.model.clone(),
        }
    }

    /// The order "cheapest" sorts by.
    pub fn cost_key(&self) -> (u128, Effort, HarnessId, &ModelName, MachineId) {
        let price = self.price.map_or(u128::MAX, blended);
        (price, self.effort, self.harness, self.model, self.machine)
    }
}

/// The blended list price of a level, in micro-dollars per four million tokens: three million
/// input and one million output at its base rates.
pub(crate) fn blended(price: &Price) -> u128 {
    3 * u128::from(price.rates.input.micros()) + u128::from(price.rates.output.micros())
}

/// The builder's currently selected model and effort for the chief, from the latest
/// `BuilderToCeo` message in the chat. A later message sent on Auto (`None`) clears an earlier
/// explicit selection; otherwise the chosen model and effort stick across all subsequent turns of
/// the chief until the builder changes the selection.
pub fn ceo_builder_selection(project: &ProjectState) -> (Option<ModelName>, Option<Effort>) {
    project
        .chat()
        .iter()
        .rev()
        .find_map(|item| {
            let x100_core::fold::ChatItem::Message(id) = item.item else {
                return None;
            };
            let m = project.message(id)?;
            (m.message.route == x100_core::message::Route::BuilderToCeo)
                .then(|| (m.message.model.clone(), m.message.effort))
        })
        .unwrap_or((None, None))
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
    /// Optional standing harness/provider/model pin on the agent (`None` = Auto). Overridden by a
    /// per-turn `model` choice from the builder.
    pub pin: Option<DriverPin>,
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
            pin: None,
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

/// A harness that failed for a reason only the builder can fix is not tried again until it is
/// unblocked: no wait cures a refused key or a missing program.
pub(crate) fn blocked(ask: &Ask, c: &Candidate) -> Result<(), Incompatible> {
    match ask.world.daemon.is_blocked(c.harness) {
        Some(_) => Err(Incompatible::HarnessBlocked(c.harness)),
        None => Ok(()),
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
    match c.login {
        Some(login)
            if ask.occupancy.on_login(login) >= daemon.settings().terminal_drivers_per_login =>
        {
            Err(Incompatible::LoginFull {
                login: login.clone(),
            })
        }
        _ => Ok(()),
    }
}

pub(crate) fn budget(ask: &Ask, _: &Candidate) -> Result<(), Incompatible> {
    ask.budget()
}

/// Whether `(harness, model)` satisfies the agent's standing pin, when no per-turn builder model
/// override is active.
pub(crate) fn pin_matches(ask: &Ask, harness: HarnessId, model: &ModelName) -> bool {
    if ask.model.is_some() {
        return true;
    }
    let Some(pin) = &ask.pin else {
        return true;
    };
    ask.world
        .daemon
        .harness(harness)
        .is_some_and(|h| pin.matches(h, model))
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
        .filter(|h| on_machine && installed.harnesses.contains(&h.id))
        .filter(|h| ask.model.is_some() || ask.pin.as_ref().is_none_or(|p| p.matches_harness(h)));
    for h in harnesses {
        let account = Account::of(h);
        for offer in h.models.iter().filter(|m| match (&ask.model, &ask.pin) {
            (Some(wanted), _) => m.model == *wanted,
            (None, Some(pin)) => match &pin.model {
                Some(wanted) => m.model == *wanted,
                None => ask.floor.is_none_or(|f| m.tier >= f),
            },
            (None, None) => ask.floor.is_none_or(|f| m.tier >= f),
        }) {
            let before = out.len();
            out.extend(levels(ask, h.id, h.login.as_ref(), &account, offer));
            no_level |= out.len() == before;
        }
    }
    out.sort_by(|a, b| a.cost_key().cmp(&b.cost_key()));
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
