//! Harnesses, the models they run, machines, cool-offs and one-off calls. These belong to the
//! daemon, not to a project, except one-off calls, which a project pays for.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::decision::DecisionProvider;
use crate::effort::Effort;
use crate::id::{
    ActionId, AgentId, CredentialRef, HarnessId, MachineId, MessageId, OneOffCallId, TaskId,
    TrialId,
};
use crate::money::Price;
use crate::time::Timestamp;

/// Which model provider / agent program a connected harness account runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessProvider {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl HarnessProvider {
    pub const ALL: [HarnessProvider; 3] = [
        HarnessProvider::ClaudeCode,
        HarnessProvider::Codex,
        HarnessProvider::Antigravity,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HarnessProvider::ClaudeCode => "Claude Code",
            HarnessProvider::Codex => "Codex",
            HarnessProvider::Antigravity => "Antigravity",
        }
    }

    /// The harness kind used for this provider, depending on whether it runs on a local login or
    /// an API key.
    pub fn kind(self, login: bool) -> HarnessKind {
        match (self, login) {
            (HarnessProvider::ClaudeCode, true) => HarnessKind::ClaudeCodeTerminal,
            (HarnessProvider::ClaudeCode, false) => HarnessKind::ClaudeCode,
            (HarnessProvider::Codex, true) => HarnessKind::CodexTerminal,
            (HarnessProvider::Codex, false) => HarnessKind::Codex,
            (HarnessProvider::Antigravity, true) => HarnessKind::AntigravityLogin,
            (HarnessProvider::Antigravity, false) => HarnessKind::Antigravity,
        }
    }

    /// The provider host an API key for this provider is scoped to.
    pub fn api_host(self) -> &'static str {
        match self {
            HarnessProvider::ClaudeCode => "api.anthropic.com",
            HarnessProvider::Codex => "api.openai.com",
            HarnessProvider::Antigravity => "generativelanguage.googleapis.com",
        }
    }

    /// Default login directory hint for this provider.
    pub fn default_login_hint(self) -> &'static str {
        match self {
            HarnessProvider::ClaudeCode => "~/.claude",
            HarnessProvider::Codex => "~/.codex",
            HarnessProvider::Antigravity => "~/.gemini/antigravity-cli",
        }
    }
}

/// How a builder-connected harness account authenticates with its provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessAuth {
    /// Local subscription login directory (e.g. `~/.claude`, `~/.codex`, `~/.gemini/antigravity-cli`).
    Login(Login),
    /// An API key stored in x100's vault and injected by the egress proxy.
    ApiKey(CredentialRef),
}

/// A provider account connected by the builder so multiple distinct accounts per provider can run
/// with seamless handover.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HarnessAccount {
    pub id: HarnessId,
    pub provider: HarnessProvider,
    /// Optional display label chosen by the builder to distinguish accounts (e.g. "Work Max").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub auth: HarnessAuth,
}

/// A provider's model, by the name its harness passes to the provider.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelName(pub String);

/// An explicit harness, provider family, and/or model pinned to an agent so the router runs it on
/// that selection instead of auto-assigning the cheapest compatible harness. Any omitted field
/// remains automatic.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DriverPin {
    /// A specific connected harness instance (for example a particular account), by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
    /// A provider family (`claude_code`, `codex`, `antigravity`), matching any allowed harness of
    /// that provider (local login or API key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<HarnessProvider>,
    /// A specific model name (for example `gpt-5.4` or `claude-sonnet-4-6`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelName>,
}

impl DriverPin {
    pub fn is_empty(&self) -> bool {
        self.harness.is_none() && self.provider.is_none() && self.model.is_none()
    }

    /// Drops an empty pin so "all fields omitted" is stored the same as `None` (automatic).
    pub fn normalized(self) -> Option<Self> {
        (!self.is_empty()).then_some(self)
    }

    /// Whether `harness` satisfies this pin's harness and provider constraints.
    pub fn matches_harness(&self, harness: &Harness) -> bool {
        if let Some(id) = self.harness
            && harness.id != id
        {
            return false;
        }
        if let Some(provider) = self.provider
            && harness.kind.provider() != Some(provider)
        {
            return false;
        }
        true
    }

    /// Whether running `model` on `harness` satisfies this pin.
    pub fn matches(&self, harness: &Harness, model: &ModelName) -> bool {
        if !self.matches_harness(harness) {
            return false;
        }
        if let Some(wanted) = &self.model
            && model != wanted
        {
            return false;
        }
        true
    }
}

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
    /// Antigravity run headless as `agy acp`, on a Gemini API key.
    Antigravity,
    /// Antigravity run headless as `agy acp`, on the builder's local Google login.
    AntigravityLogin,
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
            HarnessKind::Antigravity => "Antigravity",
            HarnessKind::AntigravityLogin => "Antigravity, login",
            HarnessKind::Custom { name } => name,
        }
    }

    /// The provider family, or `None` for a custom harness.
    pub fn provider(&self) -> Option<HarnessProvider> {
        match self {
            HarnessKind::ClaudeCode | HarnessKind::ClaudeCodeTerminal => {
                Some(HarnessProvider::ClaudeCode)
            }
            HarnessKind::Codex | HarnessKind::CodexTerminal => Some(HarnessProvider::Codex),
            HarnessKind::Antigravity | HarnessKind::AntigravityLogin => {
                Some(HarnessProvider::Antigravity)
            }
            HarnessKind::Custom { .. } => None,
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
    /// Can resume a prior provider session in a fresh process before its prompt cache expires.
    #[serde(default)]
    pub session_resume: bool,
    /// Keeps one of the daemon's tool calls open for as long as a `wait` is held, so what reaches
    /// the agent's inbox answers its `wait` inside the turn. Without it, `wait` ends the turn and
    /// the item starts the next one.
    #[serde(default)]
    pub holds_calls: bool,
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
    /// The builder's login its drivers run on, for a harness run on a local subscription login.
    /// Every harness on one login shares that login's cap. A headless API-key harness has none.
    pub login: Option<Login>,
    /// Optional user-facing label distinguishing multiple accounts of the same provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Specific vault credential for an explicitly connected API-key account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<CredentialRef>,
}

impl Harness {
    /// Whether this harness has an authentication source configured (a local login, a vault API
    /// key, or a custom harness that requires neither).
    pub fn is_configured(&self) -> bool {
        self.login.is_some()
            || self.credential.is_some()
            || matches!(self.kind, HarnessKind::Custom { .. })
    }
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
    /// Routing a follow-up turn's effort tier before starting a driver.
    RouteTurn { agent: AgentId },
    /// Deciding whether a worker comment requires waking its recipients or is FYI-only.
    TriageComment { agent: AgentId },
    /// Classifying a failing merge check to detect transient flakes worth auto-retrying.
    TriageFailure { task: TaskId },
    /// Running a batch classification requested by a worker through `classify_batch`.
    ClassifyBatch { agent: AgentId },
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
