use serde::{Deserialize, Serialize};

use crate::id::{AgentId, OneOffCallId};
use crate::money::{Money, Usage};
use crate::run::Lease;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Charge {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, thiserror::Error)]
#[error("the project has reached its usage limit")]
pub struct BudgetSpent;

pub fn admits(budget: Money, spent: Money) -> Result<(), BudgetSpent> {
    if spent >= budget {
        Err(BudgetSpent)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_at_its_total_starts_nothing() {
        let budget = Money::from_micros(100);
        assert_eq!(admits(budget, Money::from_micros(99)), Ok(()));
        assert_eq!(admits(budget, Money::from_micros(100)), Err(BudgetSpent));
    }
}
