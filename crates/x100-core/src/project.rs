//! A project and its settings.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::action::AskMeAbout;
use crate::after_merge::AfterMerge;
use crate::git::CommitId;
use crate::id::HarnessId;
use crate::integration::HomeboxLink;
use crate::money::{Money, Percent};
use crate::review::{CheckCommand, MergeReview, Review};
use crate::sandbox::SandboxSetup;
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
    /// The harness accounts the builder allows in this project. Every model an allowed harness
    /// offers may run, so the models follow what each harness reports and no setting names one.
    pub allowed: BTreeSet<HarnessId>,
    /// When the chief reflects by itself. A project stored before these existed has them off.
    #[serde(default)]
    pub reflection: ReflectionSettings,
    /// Which merges wait for the builder, and the check command. A project stored before R7 has
    /// neither set: its merges wait as its "Ask me about" level says, and none is checked.
    #[serde(default)]
    pub review: Review,
    /// What the project's sandboxes are given besides the worktree. A project stored before R12
    /// has none of it.
    #[serde(default)]
    pub sandbox: SandboxSetup,
    /// Whether this project syncs with a remote GitHub repository (auto-pull and auto-push on
    /// main). Turning it on for the first time creates a private GitHub repository through the
    /// connected GitHub integration. Cloud deployments (such as Homebox) require this to be on.
    #[serde(default)]
    pub remote_repo: bool,
    /// The command run after x100 merges into main, or none. The builder's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_merge: Option<AfterMerge>,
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
        harness: HarnessId,
        allowed: bool,
    },
    /// The Homebox project it deploys to, or none.
    Homebox(Option<HomeboxLink>),
    /// The hosted repository, `owner/name` on GitHub, that x100 published its main branch to.
    Repository(String),
    /// Whether syncing with the remote GitHub repository (auto-pull and auto-push) is enabled.
    /// Enabling it creates a private repository on GitHub if none exists yet. Controllable by
    /// the builder and by managers via `update_project_settings`.
    RemoteRepo(bool),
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
    /// What the project's sandboxes show and are given. The builder's alone.
    Sandbox(SandboxSetup),
    /// The command run after x100 merges into main, or `None` for none. The builder's alone: the
    /// log refuses it from anyone else, and one run on the host is turned on only after the
    /// builder confirmed it.
    AfterMerge(Option<AfterMerge>),
}

/// What a project opened on an existing folder found there, and what x100 added to it (R12).
/// Nothing else of the folder is changed: its history, branches, remotes, ignored and uncommitted
/// files are the builder's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Opened {
    /// The branch the folder has checked out, into which the builder's tasks merge.
    pub branch: String,
    /// Where that branch was.
    pub head: CommitId,
    /// How many local branches the repository had.
    pub branches: u32,
    /// The names of its remotes. x100 never pushes to one.
    pub remotes: Vec<String>,
    pub added: Vec<Added>,
    /// Whether the folder held anything before x100 opened it: a file other than `.git` and
    /// `.x100`, or a commit. A folder that held something is an import, whose BRD, PRD and ADD
    /// are written before the project is initialized; an empty one is a new project.
    #[serde(default)]
    pub held: bool,
}

/// One thing x100 added to a folder it was opened on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Added {
    /// A git repository, since the folder had none.
    Repository,
    /// A first commit of the files there, since the repository had none to branch from.
    FirstCommit(CommitId),
    /// The line `.x100/` in `.git/info/exclude`, which keeps the agents' worktrees out of the
    /// repository without editing its `.gitignore`.
    Excluded,
}
