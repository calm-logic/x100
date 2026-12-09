use serde::{Deserialize, Serialize};

use crate::id::{AgentId, InboxItemId, WaitId};
use crate::inbox::InboxItem;
use crate::machine::{MachineKind, Rejected};
use crate::run::Incompatible;
use crate::wait::{Wait, WaitEnd};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
}

pub const LEAD_NAME: &str = "Lead";

pub fn takes_leads_name(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(LEAD_NAME)
}

pub fn agent_name(given: Option<&str>, title: &str) -> String {
    match given.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => name_from_title(title),
    }
}

pub fn name_from_title(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().take(3).collect();
    let name = words.join(" ");
    match name.as_str() {
        "" => "Agent".into(),
        n if takes_leads_name(n) => format!("{n} task"),
        _ => name,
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
    Delivered { item: InboxItemId, what: InboxItem },
    WaitOpened(Wait),
    WaitEnded { wait: WaitId, end: WaitEnd },
    NoRoom(Vec<Incompatible>),
    RoomFound,
    StillWaiting,
    WentIdle,
    Retired,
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
        }
    }
}

pub fn next(state: &AgentState, event: &AgentEvent) -> Result<AgentState, Rejected> {
    use AgentEvent as E;
    use AgentState as S;
    let next = match (state, event) {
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
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Agent,
        state: state.name(),
        event: event.name(),
    })
}
