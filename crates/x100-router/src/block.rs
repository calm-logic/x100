use x100_core::capacity::Account;
use x100_core::event::DaemonEvent;
use x100_core::fold::DaemonState;
use x100_core::harness::Blocked;
use x100_core::id::HarnessId;
use x100_core::party::Actor;

pub fn block(daemon: &DaemonState, harness: HarnessId, why: Blocked) -> Vec<(Actor, DaemonEvent)> {
    let reach = match why.holds_the_login() {
        true => on_the_login(daemon, harness),
        false => vec![harness],
    };
    reach
        .into_iter()
        .filter(|h| match daemon.is_blocked(*h) {
            Some(b) if b.why == why => false,
            Some(b) => *h == harness || b.why.holds_the_login(),
            None => true,
        })
        .map(|harness| (Actor::Daemon, DaemonEvent::HarnessBlocked { harness, why }))
        .collect()
}

pub fn unblock(daemon: &DaemonState, harness: HarnessId) -> Vec<(Actor, DaemonEvent)> {
    on_the_login(daemon, harness)
        .into_iter()
        .filter(|h| {
            daemon
                .is_blocked(*h)
                .is_some_and(|b| *h == harness || b.why.holds_the_login())
        })
        .map(|harness| (Actor::Daemon, DaemonEvent::HarnessUnblocked { harness }))
        .collect()
}

fn on_the_login(daemon: &DaemonState, harness: HarnessId) -> Vec<HarnessId> {
    let Some(account) = daemon.harness(harness).map(Account::of) else {
        return vec![harness];
    };
    daemon
        .harnesses()
        .filter(|h| Account::of(h) == account)
        .map(|h| h.id)
        .collect()
}
