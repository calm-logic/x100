//! A project and its settings.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::action::AskMeAbout;
use crate::harness::HarnessModel;
use crate::integration::HomeboxLink;
use crate::money::{Money, Percent};
use crate::review::{CheckCommand, MergeReview, Review};
use crate::signal::{AutoTrigger, ReflectEvery, ReflectionSettings};

/// What a project is called and what it is for. A new project has neither: its CEO sets them with
/// `set_up_project` once the builder has said enough, and the CEO or the builder may change them
/// later.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    /// One line saying what the project is for.
    pub intent: String,
}

/// A project's settings. Lead budgets and effort ranges show in Settings but live on the agents.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Settings {
    pub ask_me_about: AskMeAbout,
    /// The most the project may spend on models, in total.
    pub budget: Money,
    /// The lab's cap, as a share of the project's budget.
    pub lab_share: Percent,
    /// Reflection's skill edits, new skills and memory compactions are committed only when a
    /// trial in the lab supports them. Off, they are committed directly. Corrections of notes
    /// against the log are never put on trial.
    pub trial_before_commit: bool,
    /// Harnesses and models the builder allows in this project.
    pub allowed: BTreeSet<HarnessModel>,
    /// When the chief reflects by itself. A project stored before these existed has them off.
    #[serde(default)]
    pub reflection: ReflectionSettings,
    /// Which merges wait for the builder, and the check command. A project stored before R7 has
    /// neither set: its merges wait as its "Ask me about" level says, and none is checked.
    #[serde(default)]
    pub review: Review,
}

impl Settings {
    pub fn lab_cap(&self) -> Money {
        self.lab_share.of(self.budget)
    }

    /// Which merges wait for the builder: the one rule the gate holds merges by.
    pub fn merge_review(&self) -> MergeReview {
        self.review.merges_in_force(self.ask_me_about)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingChange {
    AskMeAbout(AskMeAbout),
    Budget(Money),
    LabShare(Percent),
    TrialBeforeCommit(bool),
    /// Turning one off hands the work of any driver using it to another driver.
    Allow {
        what: HarnessModel,
        allowed: bool,
    },
    /// The Homebox project it deploys to, or none.
    Homebox(Option<HomeboxLink>),
    /// The hosted repository, `owner/name` on GitHub, that x100 published its main branch to.
    Repository(String),
    /// One of the triggers on which the chief reflects by itself, turned on or off.
    Reflect {
        when: AutoTrigger,
        on: bool,
    },
    /// How often the chief reflects on a schedule, or never.
    ReflectEvery(ReflectEvery),
    /// Whether the chief applies its reflections' team changes itself. The builder's alone: the
    /// log refuses it from anyone else.
    ReshapeTeam(bool),
    /// Which merges wait for the builder, or `None` to follow "Ask me about". The builder's alone.
    MergeReview(Option<MergeReview>),
    /// The command that must pass before any merge into main, or `None` for none. The builder's
    /// alone.
    Check(Option<CheckCommand>),
}
