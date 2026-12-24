use std::collections::BTreeSet;

use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::fold::DaemonState;
use x100_core::id::HarnessId;
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_core::review::{AgentsReview, Review};

pub fn settings(daemon: &DaemonState, scripted: bool) -> Settings {
    Settings {
        effort: EffortRange::NEW_PROJECT,
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(100),

        review: Review {
            agents: AgentsReview::FinishedWork,
            ..Review::default()
        },
        sandbox: Default::default(),

        remote_repo: false,
        specs: true,
        spec_dir: x100_core::spec::SPEC_DIR.into(),
        max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
        max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
        code_mode: false,
        after_merge: None,
        pipeline: Vec::new(),
        reflection: x100_core::signal::ReflectionSettings::NEW_PROJECT,
        allowed: allowed(daemon, scripted),
    }
}

fn allowed(daemon: &DaemonState, scripted: bool) -> BTreeSet<HarnessId> {
    daemon
        .machines()
        .flat_map(|m| m.harnesses.iter())
        .filter_map(|id| daemon.harness(*id))
        .filter(|h| scripted || h.login.is_some() || h.is_on_token())
        .map(|h| h.id)
        .collect()
}
