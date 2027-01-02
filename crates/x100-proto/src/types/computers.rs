use serde::{Deserialize, Serialize};
use x100_core::bytes::Bytes;
use x100_core::id::{ComputerId, DeviceId};
pub use x100_core::outside::OutsideMessage;
use x100_core::outside::ProjectAgents;
use x100_core::time::Timestamp;

use crate::secret::{self, Secret};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListComputers {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerInfo {
    pub computer: ComputerId,
    pub name: String,
    pub gateway: String,
    pub fingerprint: String,
    pub linked_at: Timestamp,
    pub reachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerList {
    pub name: String,
    pub computers: Vec<ComputerInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InviteComputer {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkComputer {
    #[serde(with = "secret::wire")]
    pub code: Secret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkComputer {
    pub computer: ComputerId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinComputer {
    #[serde(with = "secret::wire")]
    pub secret: Secret,
    pub name: String,
    pub key: Bytes,
    pub gateway: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerJoined {
    pub name: String,
    pub key: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadComputer {
    pub gateway: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked: Vec<RevokedPhone>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedPhone {
    pub device: DeviceId,
    pub key: Bytes,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPhone {
    pub device: DeviceId,
    pub name: String,
    pub key: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerView {
    pub name: String,
    pub phones: Vec<SharedPhone>,
    pub revoked: Vec<DeviceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked_phones: Vec<RevokedPhone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refuses: Vec<DeviceId>,
    pub projects: Vec<ProjectAgents>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LeaveComputer {}
