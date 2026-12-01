//! What a new project starts with, kept in one place: what it may run on, the CEO's effort range,
//! and the budget.
//!
//! Out of the box, work runs on the builder's own local logins: every login harness found on the
//! machine is allowed, Claude Code's and Codex's terminal programs and Antigravity's local login,
//! with every model each reports it offers. The router then gives every agent, the CEO included,
//! the cheapest of those, at the lowest effort its task allows. An API-key harness runs on a key,
//! which reaches a driver only as a reference to a credential in the vault that may go to the
//! provider's host, so none is allowed until the builder adds such a credential and allows the
//! harness. Fake harnesses cost nothing, so every one found is allowed.

use std::collections::BTreeSet;

use x100_core::action::AskMeAbout;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::DaemonState;
use x100_core::id::HarnessId;
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;

/// The CEO plans the project and reviews its leads' work, which medium to high effort handles
/// well for a new project. The chief manages effort ranges from there; the builder does not set
/// them.
pub fn ceo_effort() -> EffortRange {
    EffortRange::new(Effort::Medium, Effort::High).expect("medium is below high")
}

/// A new project's settings: ask about high risk only, a hundred dollars at list price, a tenth of
/// it for the lab, and the harnesses above.
pub fn settings(daemon: &DaemonState, scripted: bool) -> Settings {
    Settings {
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(100),
        lab_share: Percent::new(10).expect("a percentage"),
        review: Default::default(),
        sandbox: Default::default(),
        trial_before_commit: false,
        remote_repo: false,
        after_merge: None,
        reflection: x100_core::signal::ReflectionSettings::NEW_PROJECT,
        allowed: allowed(daemon, scripted),
    }
}

/// Of the harnesses a machine has now: a harness the log remembers from an earlier scan, such as a
/// terminal harness whose login has gone, is not offered.
fn allowed(daemon: &DaemonState, scripted: bool) -> BTreeSet<HarnessId> {
    daemon
        .machines()
        .flat_map(|m| m.harnesses.iter())
        .filter_map(|id| daemon.harness(*id))
        .filter(|h| scripted || h.login.is_some())
        .map(|h| h.id)
        .collect()
}
