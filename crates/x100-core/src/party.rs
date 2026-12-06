use serde::{Deserialize, Serialize};

use crate::id::AgentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Builder,
    Agent(AgentId),
    Daemon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Party {
    Builder,
    Agent(AgentId),
}

impl From<Party> for Actor {
    fn from(p: Party) -> Actor {
        match p {
            Party::Builder => Actor::Builder,
            Party::Agent(a) => Actor::Agent(a),
        }
    }
}
