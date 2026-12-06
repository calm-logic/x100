//! Environments: where sandboxes run, where apps preview or deploy, and where evidence is
//! captured.
//!
//! Supported backends are `Local` (this machine) and `Homebox` (remote deployments and cloud
//! environments managed through Homebox).

pub mod http;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::id::{EnvironmentId, MachineId};

/// Where an environment runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    /// Local machine environment (local sandbox compute or local preview server).
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine: Option<MachineId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workdir: Option<PathBuf>,
    },
    /// Remote environment managed through Homebox.
    Homebox {
        /// Homebox instance base URL.
        instance: String,
        project_id: String,
        project_name: String,
        /// Homebox environment name, such as `dev`, `staging`, or `production`.
        environment: String,
    },
}

/// What role an environment plays in the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentPurpose {
    /// Runs coding agent sandboxes.
    Compute,
    /// Local or remote live app preview.
    Preview,
    Development,
    Staging,
    Production,
}

/// Current operational state of an environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentStatus {
    Active,
    Deploying,
    Stopped,
    Failed { reason: String },
}

/// A first-class execution or deployment environment attached to a project.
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
