//! When models tie on tier and price, the router picks the newest, not the first by name.
//!
//! Claude Code's discovery gives every model it can still run the same inferred price within a
//! tier, so before this the model name alone broke the tie and every worker ran on the oldest
//! model, with a fifth of the context window. The chief's Top-tier case is in `tiers.rs`.

mod common;

use std::time::Duration;

use common::{MACHINE, Project, fold_daemon, occupied, world};
use x100_core::driver::Purpose;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::DaemonEvent;
use x100_core::harness::{Harness, HarnessKind, Machine, ModelName, ModelOffer, Support, Tier};
use x100_core::id::HarnessId;
use x100_core::money::{Money, Price, Rates};
use x100_core::testing::START;
use x100_router::{Decision, Installed, Need, choose};

const CLAUDE: HarnessId = HarnessId::from_u128(2);

fn offer(model: &str, tier: Tier, dollars: (u64, u64)) -> ModelOffer {
    let price = Price {
        rates: Rates {
            input: Money::from_dollars(dollars.0),
            output: Money::from_dollars(dollars.1),
            cache_read: Money::ZERO,
            cache_write_short: Money::ZERO,
            cache_write_long: Money::ZERO,
        },
        long_context: None,
    };
    ModelOffer {
        model: ModelName(model.into()),
        tier,
        context_window: 1_000_000,
        cache_lifetime: Duration::from_secs(300),
        levels: vec![(Effort::Low, price)],
    }
}

/// The model a lead with a task at the default Mid target starts on when Claude Code offers
/// `models`. A worker under a Mid manager goes through the same ordering of options.
fn worker_gets(models: Vec<ModelOffer>) -> String {
    let daemon = fold_daemon(vec![
        DaemonEvent::MachineAdded(Machine {
            id: MACHINE,
            name: "local".into(),
            harnesses: vec![CLAUDE],
            cap: 8,
            passed_over: Vec::new(),
        }),
        DaemonEvent::HarnessAdded(Harness {
            id: CLAUDE,
            kind: HarnessKind::ClaudeCode,
            support: Support::default(),
            models,
            login: None,
            label: None,
            credential: None,
        }),
    ]);
    let mut p = Project::new(
        &[CLAUDE],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.task(Effort::Low);
    let installed = Installed {
        machine: MACHINE,
        harnesses: [CLAUDE].into(),
    };
    let occupancy = occupied(0, None);
    let w = world(&daemon, p.state(), &installed, &occupancy, START);
    let need = Need {
        agent: p.lead,
        task: None,
        purpose: Purpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        model: None,
        effort: None,
        advisory_effort: None,
        wider_than: None,
    };
    match choose(&w, &need) {
        Ok(Decision::Start { choice, .. }) => choice.model.0,
        other => panic!("no driver: {other:?}"),
    }
}

#[test]
fn at_the_same_price_the_newest_mid_model_wins() {
    // Listed oldest first and newest first, so neither the offer order nor the name order can be
    // what picks it.
    let mid = ["claude-sonnet-4-6", "claude-sonnet-5", "claude-sonnet-5-5"];
    let forward: Vec<_> = mid.iter().map(|m| offer(m, Tier::Mid, (2, 10))).collect();
    let backward: Vec<_> = forward.iter().rev().cloned().collect();
    assert_eq!(worker_gets(forward), "claude-sonnet-5-5");
    assert_eq!(worker_gets(backward), "claude-sonnet-5-5");
}

#[test]
fn a_cheaper_old_model_still_beats_a_dearer_new_one() {
    let models = vec![
        offer("claude-sonnet-5-5", Tier::Mid, (3, 15)),
        offer("claude-sonnet-4-6", Tier::Mid, (2, 10)),
    ];
    assert_eq!(worker_gets(models), "claude-sonnet-4-6");
}
