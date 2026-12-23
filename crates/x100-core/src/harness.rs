use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::Risk;
use crate::decision::DecisionProvider;
use crate::effort::Effort;
use crate::id::{ActionId, AgentId, CredentialRef, HarnessId, MachineId, OneOffCallId, TaskId};
use crate::machine::{MachineHealth, Reach};
use crate::money::Price;
use crate::time::Timestamp;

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

    pub fn api_host(self) -> &'static str {
        match self {
            HarnessProvider::ClaudeCode => "api.anthropic.com",
            HarnessProvider::Codex => "api.openai.com",
            HarnessProvider::Antigravity => "generativelanguage.googleapis.com",
        }
    }

    pub fn default_login_hint(self) -> &'static str {
        match self {
            HarnessProvider::ClaudeCode => "~/.claude",
            HarnessProvider::Codex => "~/.codex",
            HarnessProvider::Antigravity => "~/.gemini/antigravity-cli",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessAuth {
    Login(Login),
    ApiKey(CredentialRef),
    Token(CredentialRef),
}

impl HarnessAuth {
    pub fn credential(&self) -> Option<CredentialRef> {
        match self {
            HarnessAuth::Login(_) => None,
            HarnessAuth::ApiKey(c) | HarnessAuth::Token(c) => Some(*c),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HarnessAccount {
    pub id: HarnessId,
    pub provider: HarnessProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub auth: HarnessAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelName(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
    pub model: ModelName,
    pub effort: crate::effort::Effort,
}

impl ModelChoice {
    pub fn is(&self, harness: HarnessId, model: &ModelName) -> bool {
        self.harness.is_none_or(|h| h == harness) && self.model == *model
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    ClaudeCode,
    Codex,
    ClaudeCodeTerminal,
    CodexTerminal,
    Antigravity,
    AntigravityLogin,
    Custom { name: String },
}

impl HarnessKind {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Support {
    pub further_turns: bool,
    pub compaction: bool,
    pub context_fill: bool,
    pub permission_hook: bool,
    #[serde(default)]
    pub session_resume: bool,
    #[serde(default)]
    pub holds_calls: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Small,
    Mid,
    Top,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Small, Tier::Mid, Tier::Top];

    pub fn name(self) -> &'static str {
        match self {
            Tier::Small => "Small",
            Tier::Mid => "Mid",
            Tier::Top => "Top",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelOffer {
    pub model: ModelName,
    pub tier: Tier,
    pub context_window: u64,
    pub cache_lifetime: Duration,
    pub levels: Vec<(Effort, Price)>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Login(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Harness {
    pub id: HarnessId,
    pub kind: HarnessKind,
    pub support: Support,
    pub models: Vec<ModelOffer>,
    pub login: Option<Login>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<CredentialRef>,
}

impl Harness {
    pub fn is_codex_login(&self) -> bool {
        self.kind == HarnessKind::CodexTerminal && self.login.is_some() && self.credential.is_none()
    }

    pub fn is_on_token(&self) -> bool {
        self.kind == HarnessKind::ClaudeCodeTerminal && self.credential.is_some()
    }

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
    pub cap: u32,
    pub passed_over: Vec<PassedOver>,
    pub reach: Reach,
    pub risk_floor: Risk,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<MachineHealth>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PassedOver {
    pub kind: HarnessKind,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HarnessModel {
    pub harness: HarnessId,
    pub model: ModelName,
}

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
    PaymentRefused,
    UsageLimit {
        said: String,
        resets_at: Option<Timestamp>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backoff: Option<crate::capacity::Backoff>,
    },
}

pub const KEY_REFUSED_LIMIT: Duration = Duration::from_secs(15 * 60);

pub const PAYMENT_REFUSED_WAIT: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    KeyRefused,
    PaymentRefused,
    LoginNeeded,
    ProgramMissing,
}

impl Blocked {
    pub fn holds_the_login(self) -> bool {
        !matches!(self, Blocked::ProgramMissing)
    }

    pub fn mended_by_a_key(self) -> bool {
        matches!(self, Blocked::KeyRefused | Blocked::PaymentRefused)
    }

    pub fn retry_floor(self) -> Duration {
        match self {
            Blocked::PaymentRefused => PAYMENT_REFUSED_WAIT,
            _ => Duration::ZERO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CoolOff {
    pub of: HarnessModel,
    pub why: ProviderFailure,
    pub until: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OneOffPurpose {
    Classify {
        action: ActionId,
    },
    RouteTurn {
        agent: AgentId,
    },
    TriageComment {
        agent: AgentId,
    },
    TriageFailure {
        run: crate::id::RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<TaskId>,
    },
    ClassifyBatch {
        agent: AgentId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OneOffCall {
    pub id: OneOffCallId,
    pub purpose: OneOffPurpose,
    pub provider: DecisionProvider,
    pub model: ModelName,
}
