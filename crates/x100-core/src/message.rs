use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::harness::ModelName;
use crate::id::{AgentId, FileId, MessageId, RunId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub route: Route,
    pub body: String,
    pub attachments: Vec<FileId>,
    pub in_reply_to: Option<MessageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<Written>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Written {
    pub run: RunId,
    pub items: Vec<String>,
}

impl Written {
    pub fn shares_a_row_with(&self, other: &Written) -> bool {
        self.run == other.run && self.items.iter().any(|i| other.items.contains(i))
    }
}

impl Message {
    pub fn new(id: MessageId, route: Route, body: impl Into<String>) -> Message {
        Message {
            id,
            route,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
            written: None,
        }
    }

    pub fn is_builder_question(&self) -> bool {
        self.route == Route::LeadToBuilder
            && (self.question.is_some() || (asks_in_words(&self.body) && !asks_nothing(&self.body)))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChatPick {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fix_subagents: bool,
}

impl ChatPick {
    pub fn normalized(mut self) -> Option<ChatPick> {
        self.fix_subagents &= self.model.is_some();
        (self.model.is_some() || self.effort.is_some()).then_some(self)
    }

    pub fn fixed_model(&self) -> Option<&ModelName> {
        self.model.as_ref().filter(|_| self.fix_subagents)
    }
}

const ASKS_NOTHING: [&str; 6] = [
    "no reply needed",
    "no reply is needed",
    "no need to reply",
    "no answer needed",
    "no need to answer",
    "no response needed",
];

pub(crate) fn asks_in_words(body: &str) -> bool {
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '?'
            && chars.peek().is_none_or(|n| {
                n.is_whitespace()
                    || matches!(
                        n,
                        ')' | ']' | '"' | '\'' | '*' | '_' | '\u{201d}' | '\u{2019}' | '?' | '!'
                    )
            })
        {
            return true;
        }
    }
    false
}

pub(crate) fn asks_nothing(body: &str) -> bool {
    let flat = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    ASKS_NOTHING.iter().any(|p| flat.contains(p))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    BuilderToLead,
    BuilderToAgent { to: AgentId },
    LeadToBuilder,
    DaemonToBuilder,
    Between { from: AgentId, to: AgentId },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Question {
    pub header: String,
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub description: String,
    #[serde(default)]
    pub recommended: bool,
}

impl Question {
    pub fn validate(&self) -> Result<(), String> {
        if self.header.trim().is_empty() {
            return Err("a question needs a short header".into());
        }
        if !(2..=4).contains(&self.options.len()) {
            return Err("a question needs 2 to 4 options".into());
        }
        for (i, option) in self.options.iter().enumerate() {
            if option.label.trim().is_empty() || option.description.trim().is_empty() {
                return Err("each option needs a label and description".into());
            }
            if i != 0 && option.recommended {
                return Err("the recommended option must come first".into());
            }
        }
        Ok(())
    }
}
