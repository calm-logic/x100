use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use x100_core::id::HarnessId;
use x100_core::money::Money;
use x100_core::project::Settings;
use x100_core::review::Review;
use x100_core::signal::{ReflectEvery, ReflectionSettings};

use crate::task::{Operator, Setup};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    Solo,
    Fixed,
    Evolving,
}

impl Arm {
    pub const ALL: [Arm; 3] = [Arm::Solo, Arm::Fixed, Arm::Evolving];

    pub fn name(self) -> &'static str {
        match self {
            Arm::Solo => "solo",
            Arm::Fixed => "fixed",
            Arm::Evolving => "evolving",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Arm::Solo => "one coding agent, outside x100, told each round to improve the score",
            Arm::Fixed => "x100 with reflection off",
            Arm::Evolving => "x100 with reflection after the builder's task is accepted",
        }
    }

    pub fn reflection(self) -> Option<ReflectionSettings> {
        match self {
            Arm::Solo => None,
            Arm::Fixed => Some(ReflectionSettings {
                after_accepted: false,
                every: ReflectEvery::Off,
            }),
            Arm::Evolving => Some(ReflectionSettings::NEW_PROJECT),
        }
    }

    pub(crate) fn project_settings(
        self,
        setup: &Setup,
        operator: &Operator,
        harness: HarnessId,
    ) -> Option<Settings> {
        Some(Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: operator.ask_me_about,
            budget: setup.budget,

            remote_repo: false,
            specs: true,
            spec_dir: x100_core::spec::SPEC_DIR.into(),
            max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
            max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
            code_mode: false,
            after_merge: None,
            pipeline: Vec::new(),
            allowed: BTreeSet::from([harness]),
            reflection: self.reflection()?,
            review: review(),
            sandbox: Default::default(),
        })
    }
}

pub(crate) const SOLO_DIFFERS: [(&str, &str); 9] = [
    (
        "It is one agent with no team, no tools of x100's and no project lead.",
        "Fair: it is what the arm is. x100's project lead always delegates, so solo runs outside \
         x100, on x100's own harness adapter, sandbox, vault, proxy and gate rules.",
    ),
    (
        "It works at one fixed effort, Medium, every turn.",
        "Costs: the x100 arms choose an effort per task within the project's range, so they can \
         spend less on easy work and more on hard; solo cannot.",
    ),
    (
        "It keeps one conversation, on one connection, for the whole run.",
        "Not measured, and it may cut either way: an x100 agent's turns are handed off, its \
         connection compacted after each accepted task or retired, and the next starts from its \
         start pack, notes and inbox; solo carries all it has seen, until its harness compacts \
         it.",
    ),
    (
        "Its commands and its tool calls inside its sandbox are not put to the gate.",
        "Small cost: an x100 agent's high-risk command waits for the builder and the operator's \
         script denies it; solo's runs. Its sandbox holds only its worktree and has no way out but \
         the proxy, where its requests are ruled as an x100 agent's are.",
    ),
    (
        "Its work reaches the branch it is scored on with no merge: the runner commits it after \
         each turn.",
        "Fair: in the x100 arms no merge waits for the builder and no check command is set, so \
         in no arm does the builder's review or a check stand between the work and its score.",
    ),
    (
        "A host no rule names is judged with no decision model connected.",
        "Fair, since the pilot's daemon has none connected either (the owner's decision of \
         2026-11-28): a read goes and a write is denied. A daemon with a decision model would have \
         it judge such requests for the x100 arms.",
    ),
    (
        "A round is one turn, and the run's budget interrupts that turn.",
        "Costs: in x100 a turn running when the budget is reached finishes, so an x100 arm can go \
         over by the turns then running, and solo cannot. An x100 arm's round lasts \
         until its team comes to rest, however many turns that takes.",
    ),
    (
        "Its spend is the sum of the harness's own reports of usage, priced by x100's table.",
        "Fair: the x100 arms' ledger charges the same reports at the same prices. Whether Claude \
         Code reports usage during a turn, which the budget's interrupt needs, has not \
         been run; the provider's own figures are the check on both.",
    ),
    (
        "It is told the score and the failures' names after each round as its next turn's input.",
        "Fair: the runner gives the x100 project lead the same text as the ask of the \
         builder's task for the round, the count and at most nineteen names, never a step.",
    ),
];

pub fn review() -> Review {
    Review {
        merges: Some(false),
        check: None,
        agents: x100_core::review::AgentsReview::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_benchmark_s_document_lists_every_way_solo_differs() {
        let doc = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/BENCHMARK.md"
        ))
        .unwrap();
        let doc = doc.split_whitespace().collect::<Vec<_>>().join(" ");
        for (what, why) in SOLO_DIFFERS {
            assert!(doc.contains(&format!("| {what} | {why} |")), "{what}");
        }
    }

    #[test]
    fn the_x100_arms_state_one_review_setting_no_merge_waits_and_no_check() {
        let task = crate::task::Task::read(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build"
        )))
        .unwrap();
        let harness = HarnessId::from_u128(1);
        let settings = |arm: Arm| arm.project_settings(&task.fake, &task.operator, harness);
        assert_eq!(settings(Arm::Solo), None, "solo has no project");
        let stated = Review {
            merges: Some(false),
            check: None,
            agents: x100_core::review::AgentsReview::default(),
        };
        let (fixed, mut evolving) = (
            settings(Arm::Fixed).unwrap(),
            settings(Arm::Evolving).unwrap(),
        );
        for (arm, s) in [(Arm::Fixed, &fixed), (Arm::Evolving, &evolving)] {
            assert_eq!(s.review, stated, "{arm}'s review settings");
        }
        evolving.reflection = fixed.reflection;
        assert_eq!(fixed, evolving, "the x100 arms differ only in reflection");
    }
}

impl fmt::Display for Arm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Arm {
    type Err = String;

    fn from_str(s: &str) -> Result<Arm, String> {
        Arm::ALL
            .into_iter()
            .find(|a| a.name() == s)
            .ok_or_else(|| format!("no arm {s:?}: solo, fixed or evolving"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Given {
    pub budget: Money,
    pub harness: String,
    pub model: String,
    pub project: Option<Settings>,
}
