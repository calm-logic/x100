//! Whether the state a client holds is the daemon's state now, worked out in one place and said
//! the same way by the app, the terminal and the builder's MCP server. A client that lost the
//! daemon keeps its last snapshot, so a view or a tool reading it would answer from before.

use x100_proto::Mismatch;

/// Why the held state is not the daemon's now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stale {
    /// The connection is down: the daemon stopped, or is starting again. The client connects
    /// again by itself when a daemon of its build answers.
    Lost,
    /// The daemon answering now is another build, which this client cannot read.
    OtherBuild(Mismatch),
}

/// How each client is started again, for the last sentence of [`Stale::says`].
pub const RESTART_MCP: &str = "restart the MCP server";
pub const RESTART_TERMINAL: &str = "quit (q) and start x100 again";
pub const RESTART_APP: &str = "quit the app and open it again";

impl Stale {
    /// What is wrong, that nothing is answered from what was held before, and how to recover.
    /// `restart` is how this client is started again, as [`RESTART_MCP`] says it.
    pub fn says(&self, restart: &str) -> String {
        match self {
            Stale::Lost => format!(
                "The connection to the daemon is lost, so nothing is shown or done from what was \
                 held before. It connects again by itself once the daemon runs: if it stopped, \
                 start it (x100d). If it does not come back, {restart}."
            ),
            Stale::OtherBuild(m) => format!(
                "The daemon now runs another build, so nothing is shown or done from what was \
                 held before: {m}. If the daemon is the build you want, {restart}, so it is the \
                 daemon's build too."
            ),
        }
    }
}
