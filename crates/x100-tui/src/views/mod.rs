pub mod agents;
pub mod budget;
pub mod card;
pub mod chat;
pub mod file;
pub mod integrations;
pub mod log;
pub mod preview;
pub mod review;
pub mod settings;
pub mod specs;
pub mod tasks;
pub mod thread;

use x100_core::fold::{DaemonState, ProjectState};

pub struct Ctx<'a> {
    pub p: &'a ProjectState,
    pub d: &'a DaemonState,
    pub width: usize,
    pub files: &'a crate::files::Found,
}

pub fn role(p: &ProjectState, id: x100_core::id::AgentId) -> String {
    p.agent(id)
        .map_or_else(|| "An agent".into(), |a| a.name.clone())
}
