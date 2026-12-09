mod common;

use common::*;
use x100_core::effort::EffortRange;
use x100_core::id::RunId;
use x100_core::ledger::{ChargeSource, CostBasis};
use x100_core::money::{Money, Usage};
use x100_core::run::Lease;
use x100_router::bill;

const LEASE: Lease = Lease::first(RunId::from_u128(77));

fn project() -> Project {
    Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50))
}

#[test]
fn each_turn_is_charged_to_the_project_with_its_agent_and_lease() {
    let p = project();
    for agent in [p.lead, p.tech] {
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
        .expect("the project exists");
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
        assert!(!billed.spends_budget);
    }
}

#[test]
fn a_charge_that_spends_the_project_budget_says_so_once() {
    let mut p = project();
    let charge = |p: &Project, micros| {
        bill(
            p.state(),
            LEASE,
            p.tech,
            Usage::default(),
            Money::from_micros(micros),
            CostBasis::Reported,
        )
        .unwrap()
    };
    assert!(!charge(&p, 49_000_000).spends_budget);
    p.spend(49_000_000);
    assert!(!charge(&p, 999_999).spends_budget, "a micro is left");
    assert!(charge(&p, 1_000_000).spends_budget);
    p.spend(1_000_000);
    assert!(
        !charge(&p, 1).spends_budget,
        "a budget already spent is not spent again"
    );
}
