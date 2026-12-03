//! Messages between agents, and between the builder and the CEO, which is the chat.

use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::harness::ModelName;
use crate::id::{AgentId, FileId, MessageId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub route: Route,
    pub body: String,
    pub attachments: Vec<FileId>,
    pub in_reply_to: Option<MessageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
}

impl Message {
    /// A question from the chief that calls for a builder reply: a decision card (an explicit
    /// `question`, which counts without punctuation) or a written question.
    pub fn is_builder_question(&self) -> bool {
        self.route == Route::CeoToBuilder
            && (self.question.is_some() || (asks_in_words(&self.body) && !asks_nothing(&self.body)))
    }
}

/// The model and effort the builder picked in the chat, which the chief's turns run on until the
/// builder picks something else or Auto. The project keeps it, so every client shows the same.
/// Either part left `None` is the router's to choose; a pick with neither is Auto, kept as no
/// pick at all. With `fix_subagents`, every other agent of the project runs on the picked model
/// too, each at its own effort, so a run can be held to one model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChatPick {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    /// Leads, workers and lab drivers run on `model` as well. A log written before the flag
    /// existed reads as off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fix_subagents: bool,
}

impl ChatPick {
    /// The pick as the project keeps it: `None` for Auto. Subagents are fixed only to a model,
    /// so a pick of an effort alone never fixes them.
    pub fn normalized(mut self) -> Option<ChatPick> {
        self.fix_subagents &= self.model.is_some();
        (self.model.is_some() || self.effort.is_some()).then_some(self)
    }

    /// The model every agent of the project runs on, when subagents are fixed to the pick.
    pub fn fixed_model(&self) -> Option<&ModelName> {
        self.model.as_ref().filter(|_| self.fix_subagents)
    }
}

/// The ways a builder says a message asks nothing of the chief, as in "No reply needed." Read
/// without regard to case or line breaks. The owner's decision of 2026-11-28: such a message never
/// counts as unanswered.
const ASKS_NOTHING: [&str; 6] = [
    "no reply needed",
    "no reply is needed",
    "no need to reply",
    "no answer needed",
    "no need to answer",
    "no response needed",
];

/// Whether `body` asks something in words: a question mark that ends a sentence, so one in a link's
/// query (`page?id=3`) does not count.
pub fn asks_in_words(body: &str) -> bool {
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

/// Whether `body` says it needs no reply, so the chief has nothing to answer.
pub fn asks_nothing(body: &str) -> bool {
    let flat = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    ASKS_NOTHING.iter().any(|p| flat.contains(p))
}

/// Who a message goes between. There is one chat per project, with the CEO: the builder messages
/// only the CEO, and only the CEO messages the builder, apart from the daemon's own notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    BuilderToCeo,
    BuilderToAgent {
        to: AgentId,
    },
    CeoToBuilder,
    /// The daemon's notice in the chat, such as the project reaching its budget, which a CEO turn
    /// could not be paid for.
    DaemonToBuilder,
    Between {
        from: AgentId,
        to: AgentId,
    },
}

/// A single decision, carried with its message so every client draws the same choices.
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
