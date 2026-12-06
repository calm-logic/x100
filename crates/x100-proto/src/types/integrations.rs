use serde::{Deserialize, Serialize};
use x100_core::id::ProjectId;
use x100_core::integration::{GitHubConnection, HomeboxConnection, HomeboxLink, HomeboxWay};

use crate::secret::{self, Secret};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListIntegrations {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationList {
    pub homebox: HomeboxStatus,
    pub github: GitHubStatus,
    pub gitlab: GitLabStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeboxStatus {
    pub connected: Option<HomeboxConnection>,
    pub local: Option<String>,
    pub default_way: HomeboxWay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GitLabStatus {
    pub connected: bool,
    pub logged_in: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConnectGitLab {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubMethod {
    LocalGh,
    DeviceFlow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubStatus {
    pub connected: Option<GitHubConnection>,
    pub ways: Vec<GitHubMethod>,
    pub default_way: Option<GitHubMethod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum ConnectHomebox {
    Local,
    Address {
        address: String,
        #[serde(with = "secret::wire")]
        key: Secret,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeboxConnected {
    pub connection: HomeboxConnection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectGitHub {
    pub way: GitHubMethod,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubConnecting {
    Connected {
        account: String,
    },
    Approve {
        user_code: String,
        verification_uri: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Integration {
    Homebox,
    GitHub,
    GitLab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectIntegration {
    pub integration: Integration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ListHomeboxProjects {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeboxProject {
    pub name: String,
    pub repo_full_name: String,
    pub managed: bool,
    pub environments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeboxProjects {
    pub projects: Vec<HomeboxProject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkHomebox {
    pub project: ProjectId,
    pub homebox_project: String,
    pub environment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeboxLinked {
    pub link: HomeboxLink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkHomebox {
    pub project: ProjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployProject {
    pub project: ProjectId,
    pub environment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDeployed {
    pub address: Option<String>,
    pub commit: String,
}
