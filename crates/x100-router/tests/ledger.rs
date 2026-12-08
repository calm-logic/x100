mod common;

use common::*;
use x100_core::agent::{Agent, Position};
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, RunId};
use x100_core::ledger::{BudgetReached, ChargeSource, CostBasis, Payer};
use x100_core::money::{Money, Usage};
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_router::bill;

fn worker(p: &mut Project, id: u128, parent: AgentId) -> AgentId {
    let id = AgentId::from_u128(id);
    p.b.push(
        Actor::Agent(parent),
        ProjectEvent::AgentAdded(Agent {
            id,
            role: format!("W{id}"),
            charter: "c".into(),
            position: Position::Worker {
                parent,
                effort: None,
                manager: false,
                budget: None,
            },
            appearance: Default::default(),
            max_concurrency: 1,
        }),
    );
    id
}

const LEASE: Lease = Lease::first(RunId::from_u128(77));

fn project() -> Project {
    Project::new(
        &[CHEAP],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    )
}

#[test]
fn each_turn_is_charged_to_the_line_that_pays_for_its_agent() {
    let mut p = project();
    let (lead, team_lead) = (p.lead, p.team_lead);
    let under_team_lead = worker(&mut p, 10, team_lead);
    let below_that = worker(&mut p, 11, under_team_lead);
    let under_lead = worker(&mut p, 12, lead);
    let cases = [
        (lead, Payer::Project),
        (team_lead, Payer::TeamLead(team_lead)),
        (under_team_lead, Payer::TeamLead(team_lead)),
        (below_that, Payer::TeamLead(team_lead)),
        (under_lead, Payer::Project),
    ];
    for (agent, payer) in cases {
        let usage = Usage {
            input: 10,
            output: 2,
            ..Usage::default()
        };
        let billed = bill(
            p.state(),
            LEASE,
            agent,
            usage,
            Money::from_micros(5),
            CostBasis::Listed,
        )
        .expect("on the team");
        assert_eq!(billed.charge.payer, payer, "{agent}");
        assert_eq!(
            billed.charge.source,
            ChargeSource::Turn {
                lease: LEASE,
                agent
            }
        );
        assert_eq!(
            (billed.charge.cost, billed.charge.basis, billed.charge.usage),
            (Money::from_micros(5), CostBasis::Listed, usage)
        );
    }
}

#[test]
fn a_charge_that_reaches_a_budget_says_so_once() {
    let mut p = project();
    let team_lead = p.team_lead;
    let charge = |p: &Project, micros| {
        bill(
            p.state(),
            LEASE,
            team_lead,
            Usage::default(),
            Money::from_micros(micros),
            CostBasis::Reported,
        )
        .unwrap()
    };
    assert!(charge(&p, 9_000_000).reached.is_empty());
    p.spend(Payer::TeamLead(team_lead), 9_000_000);
    assert_eq!(
        charge(&p, 1_000_000).reached,
        vec![BudgetReached::TeamLead(team_lead)]
    );
    p.spend(Payer::TeamLead(team_lead), 1_000_000);
    assert!(
        charge(&p, 1).reached.is_empty(),
        "a budget already reached is not reached again"
    );
    let to_total = bill(
        p.state(),
        LEASE,
        p.lead,
        Usage::default(),
        Money::from_dollars(40),
        CostBasis::Reported,
    )
    .unwrap();
    assert_eq!(to_total.reached, vec![BudgetReached::Project]);
}
