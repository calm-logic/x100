use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use x100_core::action::Risk;
use x100_core::credential::CredentialScope;
use x100_core::decision::DecisionProvider;
use x100_core::harness::{HarnessProvider, Machine};
use x100_core::id::{CredentialRef, HarnessId, MachineId};
use x100_core::machine::{HostKey, MachineHealth, SshHost, SshUser};
use x100_core::settings::DaemonSetting;
use x100_core::time::Timestamp;

use crate::secret::{self, Secret};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub client: String,
    pub protocol: u32,
    pub build: String,
    #[serde(default)]
    pub replace_if_idle: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    pub build: String,
    pub pid: u32,
    #[serde(default)]
    pub replacing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMachineCap {
    pub machine: MachineId,
    pub cap: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListMachines {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineList {
    pub machines: Vec<Machine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanMachine {
    pub host: SshHost,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<SshUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<NonZeroU16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeysOffered {
    pub keys: Vec<HostKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddMachine {
    pub name: String,
    pub host: SshHost,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<SshUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<NonZeroU16>,
    pub host_key: HostKey,
    pub risk_floor: Risk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineJoined {
    pub machine: MachineId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmMachine {
    pub machine: MachineId,
    pub host_key: HostKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeMachine {
    pub machine: MachineId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineProbed {
    pub health: MachineHealth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMachineRiskFloor {
    pub machine: MachineId,
    pub floor: Risk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveMachine {
    pub machine: MachineId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GetRoom {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRoom {
    pub machine: MachineId,
    pub room: Option<x100_core::capacity::Room>,
    pub live: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RescanHarnesses {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseWindow {
    pub account: x100_core::capacity::Account,
    pub window: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowReleased {
    pub used: x100_core::money::Percent,
    pub resets_at: Option<x100_core::time::Timestamp>,
    pub limit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GetDaemon {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rescanned {
    pub harnesses: Vec<HarnessId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectAuth {
    Login {
        dir: String,
    },
    ApiKey {
        #[serde(with = "secret::wire")]
        key: Secret,
    },
    Token {
        #[serde(with = "secret::wire")]
        token: Secret,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectHarness {
    pub provider: HarnessProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub auth: ConnectAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessConnected {
    pub harness: HarnessId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectHarness {
    pub harness: HarnessId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDaemonSetting {
    pub setting: DaemonSetting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetClock {
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddCredential {
    pub name: String,
    #[serde(with = "secret::wire")]
    pub value: Secret,
    pub scope: CredentialScope,
    pub vault: x100_core::credential::VaultScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialAdded {
    pub credential: CredentialRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceCredential {
    pub credential: CredentialRef,
    #[serde(with = "secret::wire")]
    pub value: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeCredential {
    pub credential: CredentialRef,
    pub scope: CredentialScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveCredential {
    pub credential: CredentialRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDecisionModel {
    pub provider: DecisionProvider,
    #[serde(with = "secret::wire")]
    pub key: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionModelConnected {
    pub credential: CredentialRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectDecisionModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<DecisionProvider>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDecisionModelEnabled {
    pub provider: DecisionProvider,
    pub enabled: bool,
}
