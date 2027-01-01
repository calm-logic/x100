mod daemon;
mod project;

use serde::{Deserialize, Serialize};

pub use daemon::{DaemonEvent, Revocation, Upgrade};
pub use project::ProjectEvent;

use crate::party::Actor;
use crate::time::Timestamp;

#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Seq(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Envelope<E> {
    pub seq: Seq,
    pub at: Timestamp,
    pub by: Actor,
    pub event: E,
}
