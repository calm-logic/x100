use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::ledger::{Charge, ChargeSource, CostBasis, admits};
use x100_core::money::{Money, Usage};
use x100_core::run::Lease;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Billed {
    pub charge: Charge,
    pub spends_budget: bool,
}

pub fn bill(
    project: &ProjectState,
    lease: Lease,
    agent: AgentId,
    usage: Usage,
    cost: Money,
    basis: CostBasis,
) -> Option<Billed> {
    let budget = project.project()?.settings.budget;
    let spent = project.spent();
    let before = admits(budget, spent).is_ok();
    let after = admits(budget, spent + cost).is_ok();
    Some(Billed {
        charge: Charge {
            source: ChargeSource::Turn { lease, agent },
            usage,
            cost,
            basis,
        },
        spends_budget: before && !after,
    })
}
