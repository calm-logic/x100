use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::action::AskMeAbout;
use crate::after_merge::AfterMerge;
use crate::effort::EffortRange;
use crate::git::CommitId;
use crate::id::HarnessId;
use crate::integration::HomeboxLink;
use crate::money::Money;
use crate::pipeline::Stage;
use crate::review::{CheckCommand, Review};
use crate::sandbox::SandboxSetup;
use crate::signal::{ReflectEvery, ReflectionSettings};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub intent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Settings {
    pub ask_me_about: AskMeAbout,
    pub budget: Money,
    pub allowed: BTreeSet<HarnessId>,
    pub reflection: ReflectionSettings,
    pub review: Review,
    pub sandbox: SandboxSetup,
    #[serde(default)]
    pub remote_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_merge: Option<AfterMerge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipeline: Vec<Stage>,
    pub specs: bool,
    pub spec_dir: String,
    pub effort: EffortRange,
    pub max_delegation_depth: u32,
    #[serde(default = "default_max_open_children")]
    pub max_open_children: u32,
    #[serde(default)]
    pub code_mode: bool,
}

pub const MAX_DELEGATION_DEPTH: u32 = 4;

pub const MAX_OPEN_CHILDREN: u32 = 32;

fn default_max_open_children() -> u32 {
    MAX_OPEN_CHILDREN
}

impl Settings {
    pub fn merges_wait(&self) -> bool {
        self.review.holds(self.ask_me_about)
    }

    pub fn stages(&self) -> Vec<Stage> {
        self.after_merge
            .iter()
            .map(Stage::after_merge)
            .chain(self.pipeline.iter().cloned())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingChange {
    AskMeAbout(AskMeAbout),
    Budget(Money),
    Allow { harness: HarnessId, allowed: bool },
    Homebox(Option<HomeboxLink>),
    Repository(String),
    RemoteRepo(bool),
    ReflectAfterAccepted(bool),
    ReflectEvery(ReflectEvery),
    Effort(EffortRange),
    MergeReview(Option<bool>),
    AgentsReview(crate::review::AgentsReview),
    Check(Option<CheckCommand>),
    Sandbox(SandboxSetup),
    AfterMerge(Option<AfterMerge>),
    Pipeline(Vec<Stage>),
    Specs(bool),
    SpecDir(String),
    MaxDelegationDepth(u32),
    MaxOpenChildren(u32),
    CodeMode(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Opened {
    pub branch: String,
    pub head: CommitId,
    pub branches: u32,
    pub remotes: Vec<String>,
    pub added: Vec<Added>,
    #[serde(default)]
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Added {
    Repository,
    FirstCommit(CommitId),
    Excluded,
}
