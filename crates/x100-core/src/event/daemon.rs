use serde::{Deserialize, Serialize};

use crate::action::Risk;
use crate::bytes::Bytes;
use crate::capacity::{Account, Backoff, UsageWindow};
use crate::credential::{Credential, CredentialScope};
use crate::harness::{Blocked, CoolOff, Harness, HarnessModel, Machine, PassedOver};
use crate::id::{ComputerId, CredentialRef, DeviceId, HarnessId, JobId, MachineId, ProjectId};
use crate::job::{DaemonJob, Job, JobEvent};
use crate::machine::{HostKey, MachineHealth};
use crate::settings::DaemonSetting;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Revocation {
    pub key: Bytes,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonEvent {
    MachineAdded(Machine),
    MachineCapSet {
        machine: MachineId,
        cap: u32,
    },
    MachineHarnessesSet {
        machine: MachineId,
        harnesses: Vec<HarnessId>,
        passed_over: Vec<PassedOver>,
    },
    MachineHostKeyConfirmed {
        machine: MachineId,
        host_key: HostKey,
    },
    MachineRiskFloorSet {
        machine: MachineId,
        floor: Risk,
    },
    MachineSeen {
        machine: MachineId,
        health: MachineHealth,
    },
    MachineRemoved {
        machine: MachineId,
    },
    HarnessAdded(Harness),
    HarnessUpdated(Harness),
    CoolOffStarted {
        cool_off: CoolOff,
        ends: JobId,
    },
    CoolOffEnded(HarnessModel),
    HarnessBlocked {
        harness: HarnessId,
        why: Blocked,
    },
    HarnessUnblocked {
        harness: HarnessId,
    },
    HarnessStillBlocked {
        harness: HarnessId,
    },
    UsageReported {
        account: Account,
        windows: Vec<UsageWindow>,
        #[serde(default)]
        limit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backoff: Option<Backoff>,
    },
    BackoffReset {
        account: Account,
    },
    WindowReset {
        account: Account,
        window: String,
    },
    CredentialAdded(Credential),
    CredentialReplaced {
        credential: CredentialRef,
    },
    CredentialScopeSet {
        credential: CredentialRef,
        scope: CredentialScope,
    },
    CredentialRemoved {
        credential: CredentialRef,
    },
    ProjectAdded {
        project: ProjectId,
    },
    ProjectArchived {
        project: ProjectId,
    },
    ProjectUnarchived {
        project: ProjectId,
    },
    ProjectDeleted {
        project: ProjectId,
    },
    SettingChanged(DaemonSetting),
    JobScheduled(Job<DaemonJob>),
    Job {
        job: JobId,
        event: JobEvent,
    },
    Upgrade(Upgrade),
    DevicePaired {
        device: DeviceId,
        name: String,
        key: Bytes,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ComputerId>,
    },
    DeviceRevoked {
        device: DeviceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        learned: Option<Revocation>,
    },
    ComputerLinked {
        computer: ComputerId,
        name: String,
        key: Bytes,
        gateway: String,
        fingerprint: String,
    },
    ComputerMoved {
        computer: ComputerId,
        gateway: String,
    },
    ComputerUnlinked {
        computer: ComputerId,
    },
}

impl DaemonEvent {
    pub fn changes_project_list(&self) -> bool {
        matches!(
            self,
            Self::ProjectAdded { .. }
                | Self::ProjectArchived { .. }
                | Self::ProjectUnarchived { .. }
                | Self::ProjectDeleted { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Upgrade {
    Pending { build: String },
    Draining { turns: u32 },
    Started { from: String, to: String },
}
