//! Processes the daemon runs in an agent's sandbox, such as a dev server.
//!
//! A harness kills the background commands it started when it stops, so a process that must
//! outlive a driver is started by the daemon through `start_process`. It belongs to the sandbox, not
//! to a driver, and keeps running through a handoff.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::id::AgentId;

/// The name an agent gives a process, unique among its running ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProcessName(pub String);

/// A process as it starts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Process {
    /// The agent whose sandbox it runs in.
    pub agent: AgentId,
    pub name: ProcessName,
    pub command: String,
}

/// A port a process serves inside its sandbox, made reachable on the builder's machine. It lasts
/// as long as the process: whatever ends the process closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Exposed {
    /// The port the process listens on inside the sandbox.
    pub port: u16,
    /// Where the builder reaches it: a port of the host's loopback, never any other address.
    pub address: SocketAddr,
}

impl Exposed {
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Whether `url` is this address or a page under it.
    pub fn serves(&self, url: &str) -> bool {
        let own = self.url();
        url.strip_prefix(&own)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// How to start the project's preview server on its main branch when none is running.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PreviewCommand {
    pub command: String,
    /// The port the server listens on inside its sandbox (or on loopback when uncontained).
    pub port: u16,
}

/// Why a process stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessEnd {
    /// An agent called `stop_process`.
    Stopped,
    /// It exited by itself. No code when a signal ended it.
    Exited { code: Option<i32> },
    /// Its sandbox was destroyed.
    SandboxDestroyed,
    /// The builder took back a path its sandbox showed, as for the project's preview, which
    /// the builder starts again (PRD-87).
    AccessTakenBack,
}
