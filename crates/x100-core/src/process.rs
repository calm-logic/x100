use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::id::AgentId;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProcessName(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Process {
    pub agent: AgentId,
    pub name: ProcessName,
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Exposed {
    pub port: u16,
    pub address: SocketAddr,
}

impl Exposed {
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn serves(&self, url: &str) -> bool {
        let own = self.url();
        url.strip_prefix(&own)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PreviewCommand {
    pub command: String,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessEnd {
    Stopped,
    Exited { code: Option<i32> },
    SandboxDestroyed,
}
