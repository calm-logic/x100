use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, OneOffCallId};
use crate::money::{Money, Usage};
use crate::project::Settings;
use crate::run::Lease;
use crate::team::Team;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Payer {
    Project,
    TeamLead(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Charge {
    pub payer: Payer,
    pub source: ChargeSource,
    pub usage: Usage,
    pub cost: Money,
    pub basis: CostBasis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostBasis {
    Reported,
    Listed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeSource {
    Turn { lease: Lease, agent: AgentId },
    OneOff { call: OneOffCallId },
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    thiserror::Error,
)]
#[serde(rename_all = "snake_case")]
pub enum BudgetReached {
    #[error("the project has reached its budget")]
    Project,
    #[error("lead {0} has reached its budget")]
    TeamLead(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Budgets {
    pub project: Money,
    pub team_leads: BTreeMap<AgentId, Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Spend {
    pub project: Money,
    pub team_leads: BTreeMap<AgentId, Money>,
}

impl Spend {
    pub fn charge(&mut self, payer: Payer, cost: Money) {
        self.project += cost;
        match payer {
            Payer::Project => {}
            Payer::TeamLead(team_lead) => *self.team_leads.entry(team_lead).or_default() += cost,
        }
    }

    pub fn of(&self, payer: Payer) -> Money {
        match payer {
            Payer::Project => self.project,
            Payer::TeamLead(team_lead) => {
                self.team_leads.get(&team_lead).copied().unwrap_or_default()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("the leads' budgets add up to {team_leads:?}, more than the project's total of {total:?}")]
pub struct TeamLeadsOverTotal {
    pub team_leads: Money,
    pub total: Money,
}

impl Budgets {
    pub fn in_force(settings: &Settings, team: &Team) -> Budgets {
        Budgets {
            project: settings.budget,
            team_leads: team.team_lead_budgets().collect(),
        }
    }

    pub fn check_team_leads(&self) -> Result<(), TeamLeadsOverTotal> {
        let team_leads = self
            .team_leads
            .values()
            .fold(Money::ZERO, |sum, b| sum + *b);
        if team_leads > self.project {
            Err(TeamLeadsOverTotal {
                team_leads,
                total: self.project,
            })
        } else {
            Ok(())
        }
    }

    pub fn of(&self, payer: Payer) -> Money {
        match payer {
            Payer::Project => self.project,
            Payer::TeamLead(team_lead) => {
                self.team_leads.get(&team_lead).copied().unwrap_or_default()
            }
        }
    }

    pub fn admits(&self, spent: &Spend, payer: Payer) -> Result<(), BudgetReached> {
        if spent.project >= self.project {
            return Err(BudgetReached::Project);
        }
        let reached = match payer {
            Payer::Project => return Ok(()),
            Payer::TeamLead(team_lead) => BudgetReached::TeamLead(team_lead),
        };
        if spent.of(payer) >= self.of(payer) {
            Err(reached)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team_lead() -> AgentId {
        AgentId::from_u128(1)
    }

    fn budgets() -> Budgets {
        Budgets {
            project: Money::from_micros(100),
            team_leads: BTreeMap::from([(team_lead(), Money::from_micros(40))]),
        }
    }

    #[test]
    fn every_line_counts_against_the_project() {
        let mut spent = Spend::default();
        spent.charge(Payer::TeamLead(team_lead()), Money::from_micros(5));
        spent.charge(Payer::Project, Money::from_micros(2));
        assert_eq!(spent.of(Payer::Project), Money::from_micros(7));
        assert_eq!(
            spent.of(Payer::TeamLead(team_lead())),
            Money::from_micros(5)
        );
    }

    #[test]
    fn a_team_lead_at_its_budget_starts_nothing_while_others_carry_on() {
        let mut spent = Spend::default();
        spent.charge(Payer::TeamLead(team_lead()), Money::from_micros(40));
        assert_eq!(
            budgets().admits(&spent, Payer::TeamLead(team_lead())),
            Err(BudgetReached::TeamLead(team_lead()))
        );
        assert_eq!(budgets().admits(&spent, Payer::Project), Ok(()));
        let other = AgentId::from_u128(2);
        let mut b = budgets();
        b.team_leads.insert(other, Money::from_micros(40));
        assert_eq!(b.admits(&spent, Payer::TeamLead(other)), Ok(()));
    }

    #[test]
    fn a_project_at_its_total_starts_nothing() {
        let mut spent = Spend::default();
        spent.charge(Payer::Project, Money::from_micros(100));
        for payer in [Payer::Project, Payer::TeamLead(team_lead())] {
            assert_eq!(budgets().admits(&spent, payer), Err(BudgetReached::Project));
        }
    }

    #[test]
    fn a_team_lead_with_no_budget_set_starts_nothing() {
        let unknown = AgentId::from_u128(9);
        assert_eq!(
            budgets().admits(&Spend::default(), Payer::TeamLead(unknown)),
            Err(BudgetReached::TeamLead(unknown))
        );
    }
}
