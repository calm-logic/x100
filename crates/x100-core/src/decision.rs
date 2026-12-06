use serde::{Deserialize, Serialize};

use crate::id::CredentialRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionProvider {
    Gemini,
    #[serde(rename = "openai")]
    OpenAi,
    Jev,
}

impl DecisionProvider {
    pub const ALL: [DecisionProvider; 3] = [
        DecisionProvider::Gemini,
        DecisionProvider::OpenAi,
        DecisionProvider::Jev,
    ];

    pub fn host(self) -> &'static str {
        match self {
            DecisionProvider::Gemini => "generativelanguage.googleapis.com",
            DecisionProvider::OpenAi => "api.openai.com",
            DecisionProvider::Jev => "api.typesafe.ai",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DecisionModel {
    pub provider: DecisionProvider,
    pub credential: CredentialRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConfiguredDecisionModel {
    pub provider: DecisionProvider,
    pub credential: CredentialRef,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

impl ConfiguredDecisionModel {
    pub(crate) fn as_model(&self) -> DecisionModel {
        DecisionModel {
            provider: self.provider,
            credential: self.credential,
        }
    }
}
