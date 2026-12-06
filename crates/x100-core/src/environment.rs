pub mod http;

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
        matches!(
            self.status,
            EnvironmentStatus::Active | EnvironmentStatus::Deploying
        ) && !matches!(&self.kind, EnvironmentKind::Local { machine: Some(machine), .. } if *machine != executor)
    }
}
