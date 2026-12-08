use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, CredentialRef, ProjectId};
use crate::run::Lease;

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
    pub vault: VaultScope,
}

impl Credential {
    pub fn visible_to(&self, project: ProjectId) -> bool {
        if let VaultScope::Project(owner) = self.vault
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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialScope {
    pub hosts: BTreeSet<String>,
    pub commands: BTreeSet<String>,
    pub projects: Projects,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Projects {
    All,
    Only(BTreeSet<ProjectId>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialUse {
    pub credential: CredentialRef,
    pub agent: AgentId,
    pub lease: Option<Lease>,
    pub via: Via,
    pub outcome: UseOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Proxy { host: String },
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
    ConfigTouched,
}
