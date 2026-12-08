use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::driver::{
    ContextFill, EndReason, Failure, OverShare, PlannedReason, RetireReason, StopReason, Via,
};
use crate::id::{InboxItemId, RunId};
use crate::machine::{MachineKind, Rejected};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lease {
    pub run: RunId,
    pub generation: u32,
}

impl Lease {
    pub const fn first(run: RunId) -> Self {
        Self { run, generation: 1 }
    }

    pub const fn next(self) -> Self {
        Self {
            run: self.run,
            generation: self.generation + 1,
        }
    }
}

impl fmt::Display for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.run, self.generation)
    }
}

impl FromStr for Lease {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (run, generation) = s
            .split_once('/')
            .ok_or_else(|| format!("{s:?} is not a lease: write run_…/<generation>"))?;
        Ok(Self {
            run: run.parse().map_err(|e| format!("{run:?}: {e}"))?,
            generation: generation
                .parse()
                .map_err(|_| format!("{generation:?} is not a generation"))?,
        })
    }
}

impl Serialize for Lease {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Lease {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Fenced {
    #[error("lease {lease} is stale: the run's live lease is generation {}", live.generation)]
    Stale { lease: Lease, live: Lease },
    #[error("lease {lease} has ended and its run has no live lease")]
    Ended { lease: Lease },
}

pub fn admit(live: Option<Lease>, lease: Lease) -> Result<(), Fenced> {
    match live {
        Some(live) if live == lease => Ok(()),
        Some(live) => Err(Fenced::Stale { lease, live }),
        None => Err(Fenced::Ended { lease }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Starting,
    Running,
    Warm,
    Compacting,
    HandingOff(PlannedReason),
    Ended(EndReason),
    Failed(Failure),
}

impl LeaseState {
    pub const INITIAL: LeaseState = LeaseState::Starting;

    pub fn is_live(&self) -> bool {
        !matches!(self, LeaseState::Ended(_) | LeaseState::Failed(_))
    }

    pub fn name(&self) -> &'static str {
        match self {
            LeaseState::Starting => "Starting",
            LeaseState::Running => "Running",
            LeaseState::Warm => "Warm",
            LeaseState::Compacting => "Compacting",
            LeaseState::HandingOff(_) => "HandingOff",
            LeaseState::Ended(_) => "Ended",
            LeaseState::Failed(_) => "Failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseEvent {
    TurnStarted { given: Vec<InboxItemId> },
    TurnEnded,
    ItemsGiven { given: Vec<InboxItemId>, via: Via },
    TurnInterrupted,
    ContextReported(ContextFill),
    OverShare(OverShare),
    CompactionStarted,
    Compacted,
    HandoffStarted(PlannedReason),
    Retired(RetireReason),
    Stopped(StopReason),
    Failed(Failure),
}

impl LeaseEvent {
    pub fn name(&self) -> &'static str {
        match self {
            LeaseEvent::TurnStarted { .. } => "TurnStarted",
            LeaseEvent::TurnEnded => "TurnEnded",
            LeaseEvent::ItemsGiven { .. } => "ItemsGiven",
            LeaseEvent::TurnInterrupted => "TurnInterrupted",
            LeaseEvent::ContextReported(_) => "ContextReported",
            LeaseEvent::OverShare(_) => "OverShare",
            LeaseEvent::CompactionStarted => "CompactionStarted",
            LeaseEvent::Compacted => "Compacted",
            LeaseEvent::HandoffStarted(_) => "HandoffStarted",
            LeaseEvent::Retired(_) => "Retired",
            LeaseEvent::Stopped(_) => "Stopped",
            LeaseEvent::Failed(_) => "Failed",
        }
    }
}

pub fn next(state: &LeaseState, event: &LeaseEvent) -> Result<LeaseState, Rejected> {
    use LeaseEvent as E;
    use LeaseState as S;
    let next = match (state, event) {
        (S::Ended(_) | S::Failed(_), _) => None,
        (S::Starting | S::Warm, E::TurnStarted { .. }) => Some(S::Running),
        (S::Running, E::TurnEnded | E::TurnInterrupted) => Some(S::Warm),
        (S::Running, E::ItemsGiven { .. }) => Some(S::Running),
        (S::HandingOff(reason), E::TurnEnded) => Some(S::Ended(EndReason::HandedOff(*reason))),
        (live, E::ContextReported(_)) => Some(live.clone()),
        (S::Warm, E::OverShare(_)) => Some(S::Warm),
        (S::Warm, E::CompactionStarted) => Some(S::Compacting),
        (S::Compacting, E::Compacted) => Some(S::Warm),
        (S::Warm, E::HandoffStarted(reason)) => Some(S::HandingOff(*reason)),
        (S::Warm, E::Retired(why)) => Some(S::Ended(EndReason::Retired(*why))),
        (_, E::Stopped(why)) => Some(S::Ended(EndReason::Stopped(*why))),
        (_, E::Failed(failure)) => Some(S::Failed(failure.clone())),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Lease,
        state: state.name(),
        event: event.name(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_round_trips_through_its_text_form() {
        let lease = Lease {
            run: RunId::from_u128(7),
            generation: 3,
        };
        let text = lease.to_string();
        assert!(text.starts_with("run_") && text.ends_with("/3"));
        assert_eq!(text.parse::<Lease>(), Ok(lease));
        assert_eq!(
            serde_json::to_string(&lease).unwrap(),
            format!("\"{text}\"")
        );
    }

    #[test]
    fn only_the_live_generation_is_admitted() {
        let first = Lease::first(RunId::from_u128(1));
        let second = first.next();
        assert_eq!(admit(Some(second), second), Ok(()));
        assert_eq!(
            admit(Some(second), first),
            Err(Fenced::Stale {
                lease: first,
                live: second
            })
        );
        assert_eq!(admit(None, first), Err(Fenced::Ended { lease: first }));
        assert!(
            admit(Some(second), first)
                .unwrap_err()
                .to_string()
                .contains("generation 2")
        );
    }
}
