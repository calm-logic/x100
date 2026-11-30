//! Inputs to automatic choice after role tier and warm-room preference.

use std::cmp::Reverse;

use x100_core::benchmark::{Coverage, SNAPSHOT};

use crate::Headroom;
use crate::rules::{self, Ask, Candidate};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Workload {
    #[default]
    Planning,
    Coding,
    Routine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Preference {
    legacy: bool,
    value_price: u128,
    value_speed: Reverse<Option<u32>>,
    missing_domain_score: bool,
    strength: Reverse<Option<u16>>,
    headroom: Reverse<Option<u8>>,
}

pub(crate) fn preference(ask: &Ask, candidate: &Candidate) -> Preference {
    if ask.model.is_some() {
        return Preference::default();
    }
    let provider = ask
        .world
        .daemon
        .harness(candidate.harness)
        .and_then(|h| h.kind.provider());
    let coverage = SNAPSHOT.offered(provider, &candidate.model.0);
    let measured = match coverage {
        Coverage::Measured(row) => Some(row),
        _ => None,
    };
    let coding = matches!(ask.workload, Workload::Coding);
    let routine = matches!(ask.workload, Workload::Routine);
    let domain = measured.and_then(|row| {
        if coding {
            row.coding_agent
        } else {
            row.intelligence_v5
        }
    });
    // Keep the fallback group separate. A missing coding score is never compared to an
    // intelligence number from a different model as though they used the same scale.
    let score = domain.or_else(|| measured.and_then(|row| row.intelligence_v5));
    let headroom = match rules::health(ask, candidate).headroom() {
        Headroom::Observed(percent) => Some(percent.value()),
        Headroom::Stale | Headroom::Unknown => None,
    };
    Preference {
        legacy: matches!(coverage, Coverage::Legacy),
        value_price: if routine { candidate.cost_key().0 } else { 0 },
        value_speed: Reverse(
            measured
                .filter(|_| routine)
                .and_then(|row| row.output_tok_per_sec),
        ),
        missing_domain_score: domain.is_none(),
        strength: Reverse(score.map(|s| (s * 100.0).round() as u16)),
        headroom: Reverse(headroom),
    }
}
