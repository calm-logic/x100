use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::event::Seq;
use crate::harness::ModelName;
use crate::id::{AgentId, FileId, MessageId, RunId};
use crate::outside::Outside;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<MessageId>,
    pub id: MessageId,
    pub route: Route,
    pub body: String,
    pub attachments: Vec<FileId>,
    pub in_reply_to: Option<MessageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<Written>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<Outside>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Written {
    pub run: RunId,
    pub items: Vec<String>,
    pub at: Timestamp,
    pub after: Seq,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatTarget {
    #[default]
    Primary,
    New,
    Thread(MessageId),
}

impl From<Option<MessageId>> for ChatTarget {
    fn from(thread: Option<MessageId>) -> Self {
        thread.map_or(Self::Primary, Self::Thread)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub target: ChatTarget,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEdit {
    Rename(String),
    Remove,
    Fork(ForkPoint),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForkPoint {
    pub source: ChatTarget,
    pub through: Seq,
    pub key: String,
    pub narration: Option<String>,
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
            thread: None,
            written: None,
            outside: None,
        }
    }

    pub fn replies_to(&self, original: &Message) -> bool {
        self.in_reply_to == Some(original.id)
            && (original.route != Route::LeadToBuilder || self.route == Route::BuilderToLead)
    }

    pub fn outsider(&self) -> String {
        self.outside
            .as_ref()
            .map_or_else(|| "an agent of another project".to_owned(), Outside::words)
    }

    pub fn is_builder_question(&self) -> bool {
        self.route == Route::LeadToBuilder && self.question.is_some()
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

pub fn asks_nothing(body: &str) -> bool {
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
    ToOutside { from: AgentId, to: AgentId },
    FromOutside { from: AgentId, to: AgentId },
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
