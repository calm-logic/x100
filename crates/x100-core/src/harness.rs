//! Harnesses, the models they run, machines, cool-offs and one-off calls. These belong to the
//! daemon, not to a project, except one-off calls, which a project pays for.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::decision::DecisionProvider;
use crate::effort::Effort;
use crate::id::{ActionId, HarnessId, MachineId, MessageId, OneOffCallId, TrialId};
use crate::money::Price;
use crate::time::Timestamp;

/// A provider's model, by the name its harness passes to the provider.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelName(pub String);

/// Which agent program a harness is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    /// Claude Code run headless on stream-json, on an API key.
    ClaudeCode,
    /// Codex run headless as its app-server, on an API key.
    Codex,
    /// Claude Code's own terminal program in a pseudo-terminal, on the builder's local login.
    ClaudeCodeTerminal,
    /// Codex's own terminal program attached to its app-server, on the builder's local login.
    CodexTerminal,
    /// A harness around an LLM, built to the same interface.
    Custom { name: String },
}

impl HarnessKind {
    /// Its name in words for the builder, the same wherever it is shown.
    pub fn name(&self) -> &str {
        match self {
            HarnessKind::ClaudeCode => "Claude Code",
            HarnessKind::Codex => "Codex",
            HarnessKind::ClaudeCodeTerminal => "Claude Code, terminal",
            HarnessKind::CodexTerminal => "Codex, terminal",
            HarnessKind::Custom { name } => name,
        }
    }
}

/// What a harness can do beyond the minimum every harness must. The daemon works without each of
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Support {
    /// Without it, every turn gets a new driver.
    pub further_turns: bool,
    /// Without it, a driver is retired where it would be compacted.
    pub compaction: bool,
    pub context_fill: bool,
    pub permission_hook: bool,
}

/// How capable a model is, in classes every provider's catalogue maps onto, so a choice made by
/// class holds whatever the harness calls its models. The chief's model is chosen by tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Below the mid tier: Haiku's class. Never the chief's while a higher tier is allowed.
    Small,
    /// Sonnet's class: the least the chief runs on.
    Mid,
    /// Opus's or Fable's class: for hard work.
    Top,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Small, Tier::Mid, Tier::Top];

    /// A harness recorded before catalogues stated tiers is read as mid tier, which bars none of
    /// its models from the chief, as nothing did then. The daemon states every harness's catalogue
    /// afresh each time it starts, so this lasts only until then.
    fn before_tiers() -> Tier {
        Tier::Mid
    }
}

/// One model a harness runs, at each effort level it offers, with that level's price.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelOffer {
    pub model: ModelName,
    /// Its class, as the harness's adapter states it.
    #[serde(default = "Tier::before_tiers")]
    pub tier: Tier,
    pub context_window: u64,
    /// How long the provider keeps this model's prompt cache. A driver of it is kept warm this
    /// long between turns, so a reused driver still finds its cache.
    pub cache_lifetime: Duration,
    pub levels: Vec<(Effort, Price)>,
}

/// A provider login that terminal drivers run on: the directory its harness keeps it in, as the
/// daemon found it. x100 records where the login is and never opens it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Login(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Harness {
    pub id: HarnessId,
    pub kind: HarnessKind,
    pub support: Support,
    pub models: Vec<ModelOffer>,
    /// The builder's login its drivers run on, for a harness run as its own terminal program.
    /// Every harness on one login shares that login's cap. A headless harness has none.
    pub login: Option<Login>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Machine {
    pub id: MachineId,
    pub name: String,
    pub harnesses: Vec<HarnessId>,
    /// The most live drivers it may run at once.
    pub cap: u32,
    /// Harnesses the last scan found on the machine and could not register, and why, so the
    /// builder can see what to fix.
    pub passed_over: Vec<PassedOver>,
}

/// A harness found on a machine and not registered.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PassedOver {
    pub kind: HarnessKind,
    pub why: String,
}

/// A harness and model together: the unit the builder allows, and the unit that cools off.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HarnessModel {
    pub harness: HarnessId,
    pub model: ModelName,
}

/// A failure that looks like the provider's. Every kind but a usage limit makes a harness and
/// model cool off for every project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderFailure {
    Outage {
        detail: String,
    },
    RateLimited {
        retry_after: Option<Duration>,
    },
    KeyRefused,
    /// A subscription login used up one of its usage windows. It is neither a crash nor an
    /// outage: the login is spent until the window resets, and every harness and model on it
    /// waits for that, not for a cool-off. `said` is the harness's own words, from which the
    /// reset is read when `resets_at` is not given.
    UsageLimit {
        said: String,
        resets_at: Option<Timestamp>,
    },
}

/// Why a harness cannot be used until the builder does something. No wait cures it, so it does not
/// cool off: it is kept out of every project until the builder gives a new credential, says it
/// has logged in or put the program back, or the daemon finds the harness again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    /// The provider refused the key or the login it ran on.
    KeyRefused,
    /// It runs on the builder's own login, and there is none to run on.
    LoginNeeded,
    /// Its program could not be started: it is gone from where it was found.
    ProgramMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CoolOff {
    pub of: HarnessModel,
    pub why: ProviderFailure,
    pub until: Timestamp,
}

/// Why a one-off call was made, which also says who pays for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OneOffPurpose {
    /// The gate's classifier, for an action the rules do not cover.
    Classify { action: ActionId },
    /// The lab's judge, scoring one run of a trial against a rubric.
    Judge { trial: TrialId },
    /// Rating the builder's first message for difficulty, which picks the chief's tier and
    /// effort. Charged to the project.
    Rate { message: MessageId },
}

/// One request to a decision model, made by the daemon over HTTPS with the key's reference. It
/// is not a driver and belongs to no agent; the acting agent's payer is charged for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OneOffCall {
    pub id: OneOffCallId,
    pub purpose: OneOffPurpose,
    pub provider: DecisionProvider,
    pub model: ModelName,
}
