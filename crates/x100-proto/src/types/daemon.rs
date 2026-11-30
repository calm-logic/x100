//! Methods about the daemon, its machines, harnesses, credentials and decision model.

use serde::{Deserialize, Serialize};
use x100_core::credential::CredentialScope;
use x100_core::decision::DecisionProvider;
use x100_core::harness::HarnessProvider;
use x100_core::id::{CredentialRef, HarnessId, MachineId};
use x100_core::settings::DaemonSetting;
use x100_core::time::Timestamp;

use crate::secret::{self, Secret};

/// The first request on a connection. See [`crate::handshake`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Who is connecting, for the daemon's log: `x100-app`, `x100`.
    pub client: String,
    /// The client's [`crate::PROTOCOL_VERSION`].
    pub protocol: u32,
    /// The client's [`crate::BUILD`].
    pub build: String,
    /// Ask an outdated or stale daemon to stop gracefully when no other clients are connected and
    /// no agent turns are running, so this client can start its own daemon automatically.
    #[serde(default)]
    pub replace_if_idle: bool,
}

/// The daemon's answer to a hello from its own build, and the data of its refusal of any other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    pub build: String,
    /// The daemon's process, for a client to say which process to stop.
    pub pid: u32,
    /// True when this daemon is shutting down to let the connecting client start a newer build.
    #[serde(default)]
    pub replacing: bool,
    /// Why this daemon could not stop itself when `replace_if_idle` was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMachineCap {
    pub machine: MachineId,
    pub cap: u32,
}

/// Asks for the machine's room now: free memory and disk, measured as the router measures them
/// before a driver starts, and how many drivers are live on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GetRoom {}

/// The machine's room a moment ago. The floors the router holds it to are the daemon's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRoom {
    pub machine: MachineId,
    /// `None` when the daemon could not measure it, and then no floor refuses a driver.
    pub room: Option<x100_core::capacity::Room>,
    /// Drivers holding room on it now, across every project.
    pub live: u32,
}

/// Looks for harnesses on this machine again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RescanHarnesses {}

/// Lets a blocked harness be tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryHarnessAgain {
    pub harness: x100_core::id::HarnessId,
}

/// Releases a usage window's hold on an account, which x100 set wrongly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseWindow {
    pub account: x100_core::capacity::Account,
    pub window: String,
}

/// What the released window held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowReleased {
    pub used: x100_core::money::Percent,
    pub resets_at: Option<x100_core::time::Timestamp>,
    /// What the harness said when a turn stopped on the window, if one did.
    pub limit: Option<String>,
}

/// Reads the daemon's state: machines, harnesses, credentials, cool-offs and settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GetDaemon {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rescanned {
    /// Every harness found, new ones included.
    pub harnesses: Vec<HarnessId>,
}

/// How a builder-connected harness account authenticates with its provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectAuth {
    /// Local subscription login directory (e.g. `~/.claude-work`, `~/.codex-work`).
    Login { dir: String },
    /// Provider API key, stored in the vault and never returned.
    ApiKey {
        #[serde(with = "secret::wire")]
        key: Secret,
    },
}

/// Connects a provider account (Claude Code, Codex or Antigravity) with its own login directory
/// or API key, so multiple accounts per provider can run with seamless handover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectHarness {
    pub provider: HarnessProvider,
    /// Optional label to distinguish multiple accounts (e.g. "Work Max").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub auth: ConnectAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessConnected {
    pub harness: HarnessId,
}

/// Disconnects a builder-connected harness account and removes its vault key if it used one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectHarness {
    pub harness: HarnessId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDaemonSetting {
    pub setting: DaemonSetting,
}

/// Moves a daemon's fake clock.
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
    /// Optional explicit vault scope (`global` or `project`). When omitted, inferred from
    /// `scope.projects`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<x100_core::credential::VaultScope>,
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

/// Connects a decision model to classify: its key goes into the vault, scoped to the provider's
/// host and to no project, and the daemon's setting names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDecisionModel {
    pub provider: DecisionProvider,
    #[serde(with = "secret::wire")]
    pub key: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionModelConnected {
    /// The credential that holds the key.
    pub credential: CredentialRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectDecisionModel {
    /// Disconnect only this provider; `None` disconnects all configured providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<DecisionProvider>,
}

/// Toggles a configured decision model provider on or off without removing its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDecisionModelEnabled {
    pub provider: DecisionProvider,
    pub enabled: bool,
}
