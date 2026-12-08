use serde::{Deserialize, Serialize};

use crate::appearance::Appearance;
use crate::effort::EffortRange;
use crate::id::{AgentId, InboxItemId, WaitId};
use crate::inbox::InboxItem;
use crate::machine::{MachineKind, Rejected};
use crate::money::Money;
use crate::run::Incompatible;
use crate::wait::{Wait, WaitEnd};

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub role: String,
    pub charter: String,
    pub position: Position,
    pub appearance: Appearance,
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub max_concurrency: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Lead {
        effort: EffortRange,
    },
    TeamLead {
        effort: EffortRange,
        budget: Money,
    },
    Worker {
        parent: AgentId,
        effort: Option<EffortRange>,
        #[serde(default, skip_serializing_if = "is_false")]
        manager: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<Money>,
    },
}

impl Position {
    pub fn is_manager(&self) -> bool {
        matches!(
            self,
            Position::Lead { .. }
                | Position::TeamLead { .. }
                | Position::Worker { manager: true, .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Planned,
    Working,
    Waiting(Waiting),
    Idle,
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waiting {
    OnWaits,
    ForRoom(Vec<Incompatible>),
}

impl AgentState {
    pub(crate) const INITIAL: AgentState = AgentState::Planned;

    pub fn name(&self) -> &'static str {
        match self {
            AgentState::Planned => "Planned",
            AgentState::Working => "Working",
            AgentState::Waiting(Waiting::OnWaits) => "Waiting(OnWaits)",
            AgentState::Waiting(Waiting::ForRoom(_)) => "Waiting(ForRoom)",
            AgentState::Idle => "Idle",
            AgentState::Retired => "Retired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEvent {
    Delivered {
        item: InboxItemId,
        what: InboxItem,
    },
    WaitOpened(Wait),
    WaitEnded {
        wait: WaitId,
        end: WaitEnd,
    },
    NoRoom(Vec<Incompatible>),
    RoomFound,
    StillWaiting,
    WentIdle,
    Retired,
    EffortSet(EffortRange),
    BudgetSet(Money),
    Moved {
        under: AgentId,
    },
    Promoted {
        effort: EffortRange,
        budget: Money,
    },
    Reinstated,
    Demoted {
        parent: AgentId,
        effort: Option<EffortRange>,
    },
    CharterSet {
        charter: String,
    },
    AppearanceSet(Appearance),
    MaxConcurrencySet(u32),
}

impl AgentEvent {
    pub fn name(&self) -> &'static str {
        match self {
            AgentEvent::Delivered { .. } => "Delivered",
            AgentEvent::WaitOpened(_) => "WaitOpened",
            AgentEvent::WaitEnded { .. } => "WaitEnded",
            AgentEvent::NoRoom(_) => "NoRoom",
            AgentEvent::RoomFound => "RoomFound",
            AgentEvent::StillWaiting => "StillWaiting",
            AgentEvent::WentIdle => "WentIdle",
            AgentEvent::Retired => "Retired",
            AgentEvent::EffortSet(_) => "EffortSet",
            AgentEvent::BudgetSet(_) => "BudgetSet",
            AgentEvent::Moved { .. } => "Moved",
            AgentEvent::Promoted { .. } => "Promoted",
            AgentEvent::Reinstated => "Reinstated",
            AgentEvent::Demoted { .. } => "Demoted",
            AgentEvent::CharterSet { .. } => "CharterSet",
            AgentEvent::AppearanceSet(_) => "AppearanceSet",
            AgentEvent::MaxConcurrencySet(_) => "MaxConcurrencySet",
        }
    }
}

pub fn next(state: &AgentState, event: &AgentEvent) -> Result<AgentState, Rejected> {
    use AgentEvent as E;
    use AgentState as S;
    let next = match (state, event) {
        (S::Retired, E::Reinstated) => Some(S::Idle),
        (S::Retired, _) => None,
        (_, E::Delivered { .. }) => Some(S::Working),
        (S::Working | S::Waiting(Waiting::OnWaits), E::WaitOpened(_))
        | (S::Working, E::StillWaiting) => Some(S::Waiting(Waiting::OnWaits)),
        (S::Working | S::Waiting(_), E::WaitEnded { .. }) => Some(state.clone()),
        (S::Working | S::Waiting(Waiting::ForRoom(_)), E::NoRoom(why)) => {
            Some(S::Waiting(Waiting::ForRoom(why.clone())))
        }
        (S::Waiting(Waiting::ForRoom(_)), E::RoomFound) => Some(S::Working),
        (S::Working | S::Waiting(Waiting::ForRoom(_)), E::WentIdle) => Some(S::Idle),
        (S::Planned | S::Idle, E::Retired) => Some(S::Retired),
        (
            _,
            E::EffortSet(_)
            | E::BudgetSet(_)
            | E::Moved { .. }
            | E::Promoted { .. }
            | E::Demoted { .. }
            | E::CharterSet { .. }
            | E::AppearanceSet(_)
            | E::MaxConcurrencySet(_),
        ) => Some(state.clone()),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Agent,
        state: state.name(),
        event: event.name(),
    })
}
