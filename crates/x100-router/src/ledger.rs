use x100_core::driver::Driver;
use x100_core::fold::ProjectState;
use x100_core::ledger::{BudgetReached, Budgets, Charge, ChargeSource, CostBasis, Payer, Spend};
use x100_core::money::{Money, Usage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Billed {
    pub charge: Charge,
    pub reached: Vec<BudgetReached>,
}

pub fn bill(
    project: &ProjectState,
    driver: &Driver,
    usage: Usage,
    cost: Money,
    basis: CostBasis,
) -> Option<Billed> {
    let p = project.project()?;
    let payer = p.team.payer(driver.agent)?;
    let budgets = Budgets::in_force(&p.settings, &p.team);
    let view = project.budget()?;
    let mut spend = Spend {
        project: view.project.spent,
        leads: view.leads.iter().map(|(id, l)| (*id, l.spent)).collect(),
    };
    let before = reached(&budgets, &spend, payer);
    spend.charge(payer, cost);
    let after = reached(&budgets, &spend, payer);
    Some(Billed {
        charge: Charge {
            payer,
            source: ChargeSource::Turn {
                driver: driver.id,
                agent: driver.agent,
            },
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
        Payer::Lead(lead) => Some(BudgetReached::Lead(lead)),
    };
    if let Some(line) = line
        && spend.of(payer) >= budgets.of(payer)
    {
        out.push(line);
    }
    out
}
