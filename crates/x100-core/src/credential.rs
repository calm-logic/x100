//! Credentials by reference. No type in this crate can hold a credential's value: values go from a
//! client to the vault once and never come out, so no event can carry one.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, CredentialRef, DriverId, ProjectId};

/// Which vault owns a credential: the single global vault or one project's vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultScope {
    Global,
    Project(ProjectId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Credential {
    pub reference: CredentialRef,
    pub name: String,
    pub scope: CredentialScope,
    /// Explicit vault ownership (global vault vs a specific project's vault). Derived from
    /// `scope.projects` for credentials stored before vaults were split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<VaultScope>,
}

impl Credential {
    /// The vault that owns this credential (explicit when set, otherwise inferred from
    /// `scope.projects` for backwards compatibility with stored logs).
    pub fn vault_scope(&self) -> VaultScope {
        if let Some(v) = self.vault {
            return v;
        }
        match &self.scope.projects {
            Projects::Only(ids) if ids.len() == 1 => {
                VaultScope::Project(*ids.iter().next().expect("checked len == 1"))
            }
            _ => VaultScope::Global,
        }
    }

    /// Whether `project` may see and use this credential's placeholder reference.
    pub fn visible_to(&self, project: ProjectId) -> bool {
        if let Some(VaultScope::Project(owner)) = self.vault
            && owner != project
        {
            return false;
        }
        match &self.scope.projects {
            Projects::All => true,
            Projects::Only(ids) => ids.contains(&project),
        }
    }
}

/// Where a credential may go.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialScope {
    /// Hosts the proxy may send it to.
    pub hosts: BTreeSet<String>,
    /// Named commands the wrapper may give it to.
    pub commands: BTreeSet<String>,
    pub projects: Projects,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Projects {
    All,
    Only(BTreeSet<ProjectId>),
}

/// One use of a credential, or one refused attempt. Every use is an event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialUse {
    pub credential: CredentialRef,
    pub agent: AgentId,
    /// The driver that made the request. A call the daemon makes for an agent that has no driver
    /// yet, as the rating of the builder's first message is for the chief, has none.
    pub driver: Option<DriverId>,
    pub via: Via,
    pub outcome: UseOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// The egress proxy put it in a request to this host.
    Proxy { host: String },
    /// The wrapper gave it to this named command.
    Wrapper { command: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseOutcome {
    Injected,
    Refused(Refusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    HostNotAllowed,
    CommandNotAllowed,
    ProjectNotAllowed,
    /// The agent's changes touch the config a named tool would run a build step from.
    ConfigTouched,
    /// Lab drivers have no route to credentials.
    LabDriver,
}
