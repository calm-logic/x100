//! Waiting on what a project does rather than for a fixed time. Included by path into the app's
//! tests too.

use std::time::Duration;

use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;

use super::dump;

/// How long [`until`] lets a project work before it calls the run hung. It is not what decides a
/// test: a run that can still get there is let go on, however slow the machine, and one that
/// cannot fails as soon as nothing is left working.
pub const HUNG: Duration = Duration::from_secs(600);

/// Whether `p` is working towards something without the builder or the clock: a turn running,
/// starting or compacting, an inbox holding something for a turn (but for an agent that waits for
/// a driver, which only a change elsewhere frees), a merge underway, or an action being ruled on or
/// carried out.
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

/// Waits until `f` gives a value of `project`, for as long as the project is [`working`] towards
/// it. Once it is not, and `f` gives nothing of the daemon's own state either, nothing more comes
/// without the builder or the clock, so it fails at once with what the project is in. The client's
/// copy alone cannot say that: it folds an append an event at a time, and can look idle between
/// two events of one. So a busy machine slows a test and cannot fail it. Only for what the
/// project's agents and merges bring about: a process's end comes with nothing working, and is
/// waited for with [`until_while`].
pub async fn until<T>(
    client: &Client,
    project: ProjectId,
    what: &str,
    f: impl Fn(&ProjectState) -> Option<T>,
) -> T {
    until_while(client, project, what, working, f).await
}

/// [`until`], for as long as `busy` says the project is still on its way to it.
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
        // Seen in the client's copy, it may be the first event of an append whose others are on
        // their way: the catching up below brings them in before the test reads on.
        let found = seen.or_else(|| f(&whole));
        if found.is_none() && !busy(&whole) {
            panic!(
                "nothing is left working, and never: {what}\n{}",
                dump(client, project)
            );
        }
        // Found, or the daemon is still at it: either way the client catches up with it first, so
        // what the test reads of its copy next is at least this.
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
