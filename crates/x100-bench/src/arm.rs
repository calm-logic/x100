//! The arms of a climb, each a named set of settings, so a reader sees they differ in nothing
//! else: the same models, budgets, approval level and review settings, and only the reflection
//! settings between the two x100 arms.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use x100_core::id::HarnessId;
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;
use x100_core::review::{MergeReview, Review};
use x100_core::signal::{ReflectEvery, ReflectionSettings};

use crate::task::{Operator, Setup};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    /// One coding agent with the whole budget and a loop that says "improve the score". It runs
    /// outside x100: x100's chief works only through a lead, which the owner decided on
    /// 2026-11-14, so no x100 project is one agent.
    Solo,
    /// x100 with the team the chief first forms, never changed, and reflection off.
    Fixed,
    /// x100 with runner-owned external scoring and the chief allowed to reshape the team when
    /// the runner reports a stall.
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

    /// In words, for the report.
    pub fn describe(self) -> &'static str {
        match self {
            Arm::Solo => "one coding agent, outside x100, told each round to improve the score",
            Arm::Fixed => "x100 with the first team the chief forms, never changed, reflection off",
            Arm::Evolving => {
                "x100 with runner-owned scoring and the chief allowed to reshape the team on a \
                 reported stall"
            }
        }
    }

    /// The retained project settings for an x100 arm. Scoring is runner-owned, so project reflection
    /// stays off; the evolving arm's runner sends stall context to the chief and permits a scripted
    /// team reshape.
    pub fn reflection(self) -> Option<ReflectionSettings> {
        match self {
            Arm::Solo => None,
            Arm::Fixed => Some(ReflectionSettings {
                at_round_end: false,
                when_stalled: false,
                after_accepted: false,
                every: ReflectEvery::Off,
                reshape_team: false,
            }),
            Arm::Evolving => Some(ReflectionSettings {
                at_round_end: false,
                when_stalled: false,
                after_accepted: false,
                every: ReflectEvery::Off,
                reshape_team: true,
            }),
        }
    }

    /// The x100 project settings of this arm, or `None` for solo.
    pub fn project_settings(
        self,
        setup: &Setup,
        operator: &Operator,
        harness: HarnessId,
    ) -> Option<Settings> {
        Some(Settings {
            ask_me_about: operator.ask_me_about,
            budget: setup.budget,
            lab_share: lab_share(),
            trial_before_commit: false,
            remote_repo: false,
            allowed: BTreeSet::from([harness]),
            reflection: self.reflection()?,
            review: review(),
            sandbox: Default::default(),
        })
    }
}

/// Every way the solo arm still differs from the x100 arms, with why each is fair or what it costs
/// the comparison. The report shows it, and `docs/BENCHMARK.md` holds it word for word.
pub const SOLO_DIFFERS: [(&str, &str); 10] = [
    (
        "It is one agent with no team, no tools of x100's and no chief.",
        "Fair: it is what the arm is. x100's chief always works through a lead, so solo runs \
         outside x100, on x100's own driver, sandbox, vault, proxy and gate rules.",
    ),
    (
        "It works at one fixed effort, Medium, every turn.",
        "Costs: the x100 arms choose an effort per lead within a range, and the chief's is rated \
         from the brief, so they can spend less on easy work and more on hard; solo cannot.",
    ),
    (
        "It keeps one conversation, on one driver, for the whole run.",
        "Not measured, and it may cut either way: an x100 agent's turns are handed off, its \
         driver compacted after each accepted task or retired, and the next starts from its \
         start pack, notes and inbox; solo carries all it has seen, until its harness compacts \
         it.",
    ),
    (
        "No share of its budget is kept for the lab.",
        "Fair in money: every arm has the same budget and every dollar any agent spends counts. \
         The x100 arms may spend up to a tenth of theirs on trials in the lab, which solo has not.",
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
        "A round is one turn, and the round's budget, or the run's, interrupts that turn.",
        "Costs: in x100 a turn running when a budget is reached finishes, so an x100 arm can go \
         over by the turns then running, and solo cannot. A round ended by its budget is counted \
         in each run's result for every arm.",
    ),
    (
        "Its spend is the sum of the harness's own reports of usage, priced by x100's table.",
        "Fair: the x100 arms' ledger charges the same reports at the same prices. Whether Claude \
         Code reports usage during a turn, which the round's interrupt needs, has not been run; \
         the provider's own figures are the check on both.",
    ),
    (
        "It is told the score and the failures' names after each round directly, not through a \
         round's report and a chief.",
        "Fair: it is told what the x100 chief is told, the count and at most nineteen names, never \
         a step.",
    ),
];

/// The lab's share of an x100 arm's budget: a new project's.
pub fn lab_share() -> Percent {
    Percent::new(10).expect("a percentage")
}

/// An x100 arm's review settings. No merge waits for the builder: nobody reads one in a run, the
/// operator's script would answer each unread, and solo has no merge to hold. It is stated
/// rather than left unset, since unset follows the approval level by a rule a later build may
/// change. No check command: the score is the runner-owned scorer alone, and a check would be a
/// second gate the task does not define.
pub fn review() -> Review {
    Review {
        merges: Some(MergeReview::None),
        check: None,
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
            merges: Some(MergeReview::None),
            check: None,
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

/// What a run of an arm was given, as its result records it, so runs can be compared setting by
/// setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Given {
    pub budget: Money,
    pub round_budget: Money,
    pub harness: String,
    pub model: String,
    /// The x100 project's settings as the daemon holds them; none for solo.
    pub project: Option<Settings>,
}
