use std::time::Duration;

use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;

use super::dump;

pub const HUNG: Duration = Duration::from_secs(600);

pub fn working(p: &ProjectState) -> bool {
    use x100_core::action::ActionState;
    use x100_core::agent::{AgentState, Waiting};
    use x100_core::driver::DriverState;
    let turn = p.drivers().any(|d| {
        matches!(
            d.state,
            DriverState::Starting | DriverState::Running | DriverState::Compacting
        )
    });
    let queued = p.agents().any(|a| {
        a.inbox.waiting().next().is_some()
            && !matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
    });
    let acting = p.actions().any(|a| {
        matches!(
            a.state,
            ActionState::Proposed
                | ActionState::Classified
                | ActionState::Allowed
                | ActionState::Approved
        )
    });
    turn || queued || acting || !p.promoting().is_empty()
}

pub async fn until<T>(
    client: &Client,
    project: ProjectId,
    what: &str,
    f: impl Fn(&ProjectState) -> Option<T>,
) -> T {
    until_while(client, project, what, working, f).await
}

pub async fn until_while<T>(
    client: &Client,
    project: ProjectId,
    what: &str,
    busy: impl Fn(&ProjectState) -> bool,
    f: impl Fn(&ProjectState) -> Option<T>,
) -> T {
    loop {
        let seen = client
            .wait_for(HUNG, |s| {
                let p = s.projects.get(&project)?;
                match f(p) {
                    Some(v) => Some(Some(v)),
                    None => (!busy(p)).then_some(None),
                }
            })
            .await
            .unwrap_or_else(|_| panic!("hung waiting until {what}\n{}", dump(client, project)));
        let whole = client
            .request(x100_proto::GetProject { project })
            .await
            .expect("the project");
        let found = seen.or_else(|| f(&whole));
        if found.is_none() && !busy(&whole) {
            panic!(
                "nothing is left working, and never: {what}\n{}",
                dump(client, project)
            );
        }
        let written = whole.seq();
        client
            .wait_for(HUNG, |s| {
                (s.projects.get(&project)?.seq() >= written).then_some(())
            })
            .await
            .unwrap_or_else(|_| panic!("the client never caught up while waiting until {what}"));
        if let Some(v) = found {
            return v;
        }
    }
}
