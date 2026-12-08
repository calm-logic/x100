use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::ledger::{BudgetReached, Budgets, Charge, ChargeSource, CostBasis, Payer, Spend};
use x100_core::money::{Money, Usage};
use x100_core::run::Lease;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Billed {
    pub charge: Charge,
    pub reached: Vec<BudgetReached>,
}

pub fn bill(
    project: &ProjectState,
    lease: Lease,
    agent: AgentId,
    usage: Usage,
    cost: Money,
    basis: CostBasis,
) -> Option<Billed> {
    let p = project.project()?;
    let payer = p.team.payer(agent)?;
    let budgets = Budgets::in_force(&p.settings, &p.team);
    let view = project.budget()?;
    let mut spend = Spend {
        project: view.project.spent,
        team_leads: view
            .team_leads
            .iter()
            .map(|(id, l)| (*id, l.spent))
            .collect(),
    };
    let before = reached(&budgets, &spend, payer);
    spend.charge(payer, cost);
    let after = reached(&budgets, &spend, payer);
    Some(Billed {
        charge: Charge {
            payer,
            source: ChargeSource::Turn { lease, agent },
            usage,
            cost,
            basis,
        },
        reached: after.into_iter().filter(|r| !before.contains(r)).collect(),
    })
}

fn reached(budgets: &Budgets, spend: &Spend, payer: Payer) -> Vec<BudgetReached> {
    let mut out = Vec::new();
    if spend.project >= budgets.project {
        out.push(BudgetReached::Project);
    }
    let line = match payer {
        Payer::Project => None,
        Payer::TeamLead(team_lead) => Some(BudgetReached::TeamLead(team_lead)),
    };
    if let Some(line) = line
        && spend.of(payer) >= budgets.of(payer)
    {
        out.push(line);
    }
    out
}
