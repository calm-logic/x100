use std::cmp::Reverse;

use x100_core::capacity::Account;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{Project, ProjectState};
use x100_core::harness::{Harness, HarnessModel, Login, ModelName, ModelOffer, Tier};
use x100_core::id::{AgentId, HarnessId, MachineId};
use x100_core::money::{Money, Percent, Price};
use x100_core::run::{Incompatible, RunPurpose};
use x100_core::sandbox::disk_needed;
use x100_core::task::Assignment;

use crate::world::{Occupancy, World};

#[derive(Debug, Clone)]
pub(crate) struct Candidate<'a> {
    pub harness: HarnessId,
    pub model: &'a ModelName,
    pub tier: Tier,
    pub effort: Effort,
    pub price: Option<&'a Price>,
    pub machine: MachineId,
    pub login: Option<&'a Login>,
    pub account: Option<Account>,
    pub holds_slot: bool,
}

impl Candidate<'_> {
    pub fn of(&self) -> HarnessModel {
        HarnessModel {
            harness: self.harness,
            model: self.model.clone(),
        }
    }

    pub(crate) fn cost_key(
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

pub(crate) fn model_version(id: &str) -> Vec<u64> {
    id.split(|c: char| !c.is_ascii_digit())
        .filter(|group| !group.is_empty())
        .map(|group| group.parse().unwrap_or(u64::MAX))
        .collect()
}

pub(crate) fn blended(price: &Price) -> u128 {
    3 * u128::from(price.rates.input.micros()) + u128::from(price.rates.output.micros())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
    pub fixed: bool,
}

impl Pick {
    pub fn any(&self) -> bool {
        self.model.is_some() || self.effort.is_some()
    }
}

pub fn pick_for(project: &ProjectState, agent: AgentId, purpose: RunPurpose) -> Pick {
    let Some(p) = project.project() else {
        return Pick::default();
    };
    let lead = agent == p.lead;
    if (!lead || purpose == RunPurpose::Review)
        && let Some(model) = p.chat_pick.as_ref().and_then(|p| p.fixed_model())
    {
        return Pick {
            model: Some(model.clone()),
            effort: None,
            fixed: true,
        };
    }
    let pick = if lead {
        p.chat_pick
            .as_ref()
            .filter(|_| purpose != RunPurpose::Review)
    } else {
        project.agent_pick(agent)
    };
    pick.map_or_else(Pick::default, |pick| Pick {
        model: pick.model.clone(),
        effort: pick.effort,
        fixed: false,
    })
}

fn levels_of(ask: &Ask, model: Option<&ModelName>) -> Vec<Effort> {
    let mut levels = Vec::new();
    let mut blocked = Vec::new();
    for h in ask.world.daemon.harnesses() {
        if !ask.project.settings.allowed.contains(&h.id) || !ask.suitable(h) {
            continue;
        }
        let waiting = ask.image_generation
            && ask.world.daemon.is_blocked(h.id).is_some()
            && !ask.world.occupancy.on_trial(h.id);
        let target = if waiting { &mut blocked } else { &mut levels };
        target.extend(
            h.models
                .iter()
                .filter(|m| model.is_none_or(|id| m.model == *id))
                .flat_map(|m| m.levels.iter().map(|(e, _)| *e)),
        );
    }
    if levels.is_empty() {
        levels = blocked;
    }
    levels.sort();
    levels.dedup();
    levels
}

fn offers(ask: &Ask, effort: Effort) -> bool {
    (!ask.image_generation && ask.model.is_none())
        || levels_of(ask, ask.model.as_ref()).contains(&effort)
}

fn picked_model_effort(ask: &Ask, model: &ModelName) -> Option<Effort> {
    let levels = levels_of(ask, Some(model));
    let (range, needs) = (ask.range, ask.needs);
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

pub fn needs(project: &ProjectState, agent: AgentId, range: EffortRange) -> Effort {
    let assignment = project
        .current_task(agent)
        .and_then(|t| t.state.assignment());
    minimum_effort(assignment, range)
}

pub fn minimum_effort(assignment: Option<&Assignment>, range: EffortRange) -> Effort {
    assignment.map_or(range.min(), |a| range.clamp(a.effort))
}

pub(crate) struct Ask<'a> {
    pub world: World<'a>,
    pub project: &'a Project,
    pub range: EffortRange,
    pub needs: Effort,
    pub spent: Money,
    pub occupancy: Occupancy,
    pub stops_at: Percent,
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
    pub wider_than: Option<u64>,
    pub resumes: Option<crate::choose::Resumes>,
    pub delegates: bool,
    pub image_generation: bool,
}

impl<'a> Ask<'a> {
    pub fn new(
        world: World<'a>,
        project: &'a Project,
        range: EffortRange,
        needs: Effort,
        stops_at: Percent,
        image_generation: bool,
    ) -> Self {
        Ask {
            world,
            project,
            range,
            needs,
            spent: world.project.spent(),
            occupancy: world.occupancy.clone(),
            stops_at,
            model: None,
            effort: None,
            wider_than: None,
            resumes: None,
            delegates: false,
            image_generation,
        }
    }

    pub fn apply_pick(
        &mut self,
        agent: AgentId,
        pick: &Pick,
        listed: bool,
        advisory: Option<Effort>,
    ) -> Result<bool, Incompatible> {
        let local = agent != self.project.lead && !pick.fixed;
        if listed && (local || !pick.any()) {
            return Ok(false);
        }
        if local
            && pick
                .effort
                .is_some_and(|e| !self.range.admits(e, self.needs))
        {
            return Err(Incompatible::NoEffortInRange);
        }
        self.model.clone_from(&pick.model);
        self.effort = pick.effort.or_else(|| {
            advisory
                .map(|e| self.range.clamp(e.max(self.needs)))
                .filter(|e| offers(self, *e))
        });
        if !local
            && self.effort.is_none()
            && let Some(model) = &self.model
        {
            self.effort = picked_model_effort(self, model);
        }
        Ok(pick.any())
    }

    pub fn suitable(&self, h: &Harness) -> bool {
        !self.image_generation
            || (h.is_codex_login() && self.world.installed.harnesses.contains(&h.id))
    }

    pub fn budget(&self) -> Result<(), Incompatible> {
        x100_core::ledger::admits(self.project.settings.budget, self.spent)
            .map_err(|_| Incompatible::Budget)
    }
}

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
    if ask.project.settings.allowed.contains(&c.harness)
        && (!ask.image_generation
            || ask
                .world
                .daemon
                .harness(c.harness)
                .is_some_and(|h| ask.suitable(h)))
    {
        Ok(())
    } else {
        Err(Incompatible::NothingAllowed)
    }
}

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
        if let Some(room_each) = ask.project.settings.sandbox.build_room {
            let live = ask.world.project.live_leases().count() as u32;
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
    let cap = daemon.settings().terminal_connections_per_login;
    let live = ask.occupancy.on_login(login);
    if live >= cap {
        return Err(Incompatible::LoginFull {
            login: login.clone(),
        });
    }
    let kept = ask.occupancy.kept_on(login).min(cap.saturating_sub(1));
    if !ask.delegates && live + kept >= cap {
        return Err(Incompatible::LoginKeptForDelegators {
            login: login.clone(),
        });
    }
    Ok(())
}

pub(crate) fn budget(ask: &Ask, _: &Candidate) -> Result<(), Incompatible> {
    ask.budget()
}

pub(crate) fn candidates<'a>(ask: &Ask<'a>) -> (Vec<Candidate<'a>>, bool) {
    let world = ask.world;
    let installed = world.installed;
    let mut out = Vec::new();
    let mut no_level = false;
    let on_machine = world.daemon.machines().any(|m| m.id == installed.machine);
    let harnesses = world
        .daemon
        .harnesses()
        .filter(|h| on_machine && installed.harnesses.contains(&h.id) && ask.suitable(h));
    for h in harnesses {
        let account = Account::of(h);
        for offer in h.models.iter().filter(|m| match &ask.model {
            Some(wanted) => m.model == *wanted,
            None => true,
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
        assert_eq!(model_version("m-99999999999999999999999"), [u64::MAX]);
    }
}
