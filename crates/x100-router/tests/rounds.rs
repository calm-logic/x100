//! Rule 7 and the objective's rounds: a round that has spent its budget, or has ended and waits
//! for its score, starts no turn, a further turn on a warm driver included, whoever pays; the next
//! round lets work go on.

mod common;

use std::time::Duration;

use common::*;
use x100_core::driver::{Incompatible, Purpose};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::ledger::Payer;
use x100_core::money::Money;
use x100_core::objective::{
    Direction, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, Score, Scored,
};
use x100_core::party::Actor;
use x100_core::testing::START;
use x100_router::{Decision, Need, choose};

fn project() -> Project {
    let mut p = Project::new(
        &[CHEAP, DEAR],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.b.push(
        Actor::Builder,
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    p.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: Objective {
                command: "cat score".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(1),
                round_time: None,
                network: false,
            },
            hidden: "/data/p/objective".into(),
        },
    );
    open(&mut p, 1);
    p.task(Effort::Low);
    p
}

fn open(p: &mut Project, n: u32) {
    p.b.push(
        Actor::Daemon,
        ProjectEvent::RoundOpened(Round {
            number: RoundNo(n),
            budget: Money::from_dollars(1),
            time: None,
        }),
    );
}

fn round(p: &mut Project, n: u32, event: RoundEvent) {
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round: RoundNo(n),
            event,
        },
    );
}

fn decide(p: &Project, warm: Option<x100_router::Warm>) -> Result<Decision, Vec<Incompatible>> {
    let daemon = daemon(8, &[]);
    let installed = installed();
    let occupancy = occupied(0, None);
    let w = world(&daemon, p.state(), &installed, &occupancy, START);
    choose(
        &w,
        &Need {
            agent: p.lead,
            task: None,
            purpose: Purpose::Work,
            warm,
            avoid: Default::default(),
            in_flight: false,
            model: None,
            effort: None,
            advisory_effort: None,
            wider_than: None,
        },
    )
}

#[test]
fn an_open_round_under_its_budget_starts_turns() {
    let p = project();
    assert!(matches!(decide(&p, None), Ok(Decision::Start { .. })));
}

#[test]
fn a_round_at_its_budget_starts_no_turn_whoever_pays() {
    let mut p = project();
    // The project pays, not the lead: the round's budget stops the lead all the same.
    p.spend(Payer::Project, 1_000_000);
    assert_eq!(
        decide(&p, None).unwrap_err(),
        vec![Incompatible::RoundOver(RoundNo(1))]
    );
}

#[test]
fn an_ended_round_stops_a_warm_driver_too_until_the_next_round_opens() {
    let mut p = project();
    let warm = p.warm(mid(), Effort::Medium, 1_000);
    p.task(Effort::Low);
    round(&mut p, 1, RoundEvent::Ended(RoundEnd::Time));
    assert_eq!(
        decide(&p, Some(warm.clone())).unwrap_err(),
        vec![Incompatible::RoundOver(RoundNo(1))]
    );
    round(
        &mut p,
        1,
        RoundEvent::Scored(Scored {
            commit: None,
            outcome: EvalOutcome::Score(Score::new(1.0).unwrap()),
            best: Score::new(1.0),
            spent: Money::ZERO,
            round_spent: Money::ZERO,
            took: Duration::ZERO,
            summary: vec![],
        }),
    );
    open(&mut p, 2);
    assert!(matches!(decide(&p, Some(warm)), Ok(Decision::Reuse { .. })));
}
