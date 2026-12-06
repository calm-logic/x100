use serde::{Deserialize, Serialize};

use crate::id::CredentialRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeboxWay {
    Local,
    Address,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HomeboxConnection {
    pub way: HomeboxWay,
    pub address: String,
    pub credential: CredentialRef,
    pub primary_domain: Option<String>,
    pub github_accounts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubWay {
    LocalGh,
    DeviceFlow { credential: CredentialRef },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GitHubConnection {
    pub way: GitHubWay,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HomeboxLink {
    pub instance: String,
    pub repo_full_name: String,
    pub project_id: String,
    pub project_name: String,
    pub environment: String,
}

pub const DEFAULT_ENVIRONMENT: &str = "production";
