pub mod http;
pub mod remote;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::id::{EnvironmentId, MachineId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine: Option<MachineId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workdir: Option<PathBuf>,
    },
    Machine {
        machine: MachineId,
        workdir: String,
    },
    Homebox {
        instance: String,
        project_id: String,
        project_name: String,
        environment: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentPurpose {
    Compute,
    Preview,
    Development,
    Staging,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentStatus {
    Active,
    Deploying,
    Stopped,
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Environment {
    pub id: EnvironmentId,
    pub name: String,
    pub kind: EnvironmentKind,
    pub purpose: EnvironmentPurpose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub status: EnvironmentStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<http::ConfiguredHttp>,
}

impl Environment {
    pub fn http_available_on(&self, executor: MachineId) -> bool {
        let reaches = match &self.kind {
            EnvironmentKind::Local { machine, .. } => machine.is_none_or(|m| m == executor),
            EnvironmentKind::Machine { .. } => false,
            EnvironmentKind::Homebox { .. } => true,
        };
        reaches
            && matches!(
                self.status,
                EnvironmentStatus::Active | EnvironmentStatus::Deploying
            )
    }

    pub fn machine(&self) -> Option<(MachineId, &str)> {
        match &self.kind {
            EnvironmentKind::Machine { machine, workdir } => Some((*machine, workdir)),
            _ => None,
        }
    }
}
