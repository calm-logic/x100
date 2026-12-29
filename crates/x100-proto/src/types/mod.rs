mod computers;
mod daemon;
mod gateway;
mod integrations;
mod project;
mod repo_files;
mod repo_history;
mod stream;
mod threads;

use serde::{Deserialize, Serialize};

pub use computers::*;
pub use daemon::*;
pub use gateway::*;
pub use integrations::*;
pub use project::*;
pub use repo_files::*;
pub use repo_history::*;
pub use stream::*;
pub use threads::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Done {}
