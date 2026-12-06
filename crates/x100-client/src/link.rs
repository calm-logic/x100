use x100_proto::Mismatch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stale {
    Lost,
    OtherBuild(Mismatch),
}

pub const RESTART_MCP: &str = "restart the MCP server";
pub const RESTART_TERMINAL: &str = "quit (q) and start x100 again";
pub const RESTART_APP: &str = "quit the app and open it again";

impl Stale {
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
