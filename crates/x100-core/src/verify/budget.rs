use stateright::{Model, Property};

use super::{prove, refute};
use crate::id::InboxItemId;
use crate::ledger::{self, BudgetSpent};
use crate::money::Money;
use crate::run::{self, LeaseEvent, LeaseState};

type Admits = fn(Money, Money) -> Result<(), BudgetSpent>;

const LEASES: usize = 3;
const COSTS: [u64; 2] = [1, 3];
const MAX_COST: u64 = 3;
const TURNS_EACH: u8 = 4;

fn budget() -> Money {
    Money::from_micros(6)
}

struct Spending {
    admits: Admits,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct State {
    leases: [LeaseState; LEASES],
    turns: [u8; LEASES],
    spent: Money,
    started_past_budget: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Start(usize),
    End(usize, u64),
}

impl Model for Spending {
    type State = State;
    type Action = Step;

    fn init_states(&self) -> Vec<State> {
        vec![State {
            leases: std::array::from_fn(|_| LeaseState::Warm),
            turns: [0; LEASES],
            spent: Money::ZERO,
            started_past_budget: false,
        }]
    }

    fn actions(&self, s: &State, actions: &mut Vec<Step>) {
        for i in 0..LEASES {
            match s.leases[i] {
                LeaseState::Warm if s.turns[i] < TURNS_EACH => actions.push(Step::Start(i)),
                LeaseState::Running => actions.extend(COSTS.iter().map(|c| Step::End(i, *c))),
                _ => {}
            }
        }
    }

    fn next_state(&self, s: &State, step: Step) -> Option<State> {
        let mut s = s.clone();
        match step {
            Step::Start(i) => {
                (self.admits)(budget(), s.spent).ok()?;
                s.started_past_budget |= s.spent >= budget();
                s.leases[i] = run::next(
                    &s.leases[i],
                    &LeaseEvent::TurnStarted {
                        given: vec![InboxItemId::from_u128(1)],
                    },
                )
                .ok()?;
                s.turns[i] += 1;
            }
            Step::End(i, cost) => {
                s.leases[i] = run::next(&s.leases[i], &LeaseEvent::TurnEnded).ok()?;
                s.spent += Money::from_micros(cost);
            }
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(
                "no turn starts once the project's budget is reached",
                |_, s: &State| !s.started_past_budget,
            ),
            Property::always(
                "spend passes the project's total by at most the turns already running",
                |_, s: &State| s.spent.micros() < budget().micros() + MAX_COST * LEASES as u64,
            ),
            Property::sometimes("the project reaches its total", |_, s: &State| {
                s.spent >= budget()
            }),
        ]
    }
}

fn admits_at_the_total(budget: Money, spent: Money) -> Result<(), BudgetSpent> {
    if spent > budget {
        Err(BudgetSpent)
    } else {
        Ok(())
    }
}

#[test]
fn no_turn_starts_past_its_budget() {
    prove(
        "budget",
        Spending {
            admits: ledger::admits,
        },
    );
}

#[test]
fn a_check_that_lets_a_turn_start_at_the_total_is_caught() {
    refute(
        "budget with bug admits_at_the_total",
        Spending {
            admits: admits_at_the_total,
        },
        "no turn starts once the project's budget is reached",
    );
}
