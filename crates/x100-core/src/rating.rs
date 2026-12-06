//! The rating of the builder's requests: the project's first message, and each new task of the
//! builder's after it, while the chat's picker is on Automatic. It says how hard the request is,
//! and the tier and effort the chief works at because of it until the next rating.
//!
//! The table, which `docs/ARCHITECTURE.md` states as well:
//!
//! | Rating | Tier | Effort |
//! |---|---|---|
//! | Easy | Mid | Low |
//! | Medium | Mid | Medium |
//! | Hard | Top | High |
//! | Very hard | Top | Max |
//! | Not rated | Mid | the chief's range as it stands, Low to Medium for a new project |

use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::harness::Tier;
use crate::id::{MessageId, OneOffCallId, TaskId};
use crate::money::Percent;

/// How hard a request is, on the closed scale the decision model chooses from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Easy,
    Medium,
    Hard,
    VeryHard,
}

impl Difficulty {
    pub const ALL: [Difficulty; 4] = [
        Difficulty::Easy,
        Difficulty::Medium,
        Difficulty::Hard,
        Difficulty::VeryHard,
    ];

    /// The tier and effort work this hard gets: the top tier only for hard and very hard work.
    pub fn fit(self) -> (Tier, Effort) {
        match self {
            Difficulty::Easy => (Tier::Mid, Effort::Low),
            Difficulty::Medium => (Tier::Mid, Effort::Medium),
            Difficulty::Hard => (Tier::Top, Effort::High),
            Difficulty::VeryHard => (Tier::Top, Effort::Max),
        }
    }
}

/// The tier the chief gets when the message could not be rated. Its effort range stays the
/// default it was created with.
pub(crate) const UNRATED: Tier = Tier::Mid;

/// What came of asking the decision model.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rated {
    Answered {
        call: OneOffCallId,
        difficulty: Difficulty,
        /// How sure the model said it was. Recorded, not acted on.
        confidence: Percent,
    },
    /// No decision model is connected, so nothing was asked.
    NotConnected,
    /// An error, a refusal, a malformed reply, no answer in time, or a spent budget. `call` is the
    /// call that was made, if one was.
    NoAnswer {
        call: Option<OneOffCallId>,
        why: String,
    },
}

/// What a rating rates: the builder's first message, which comes before the chief has a task, or
/// a task of the builder's opened after it. Stored flattened, as `"message"` or `"task"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rates {
    Message(MessageId),
    Task(TaskId),
}

impl From<MessageId> for Rates {
    fn from(m: MessageId) -> Self {
        Rates::Message(m)
    }
}

impl From<TaskId> for Rates {
    fn from(t: TaskId) -> Self {
        Rates::Task(t)
    }
}

/// The rating of one of the builder's requests and what it gives the chief. The tier and effort
/// are the table's at the time, kept so a later table does not change what a stored rating meant.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChiefRating {
    #[serde(flatten)]
    pub of: Rates,
    pub rated: Rated,
    /// The least tier the chief's new drivers run on, while the builder allows one that high.
    pub tier: Tier,
    /// The chief's effort: its range becomes this alone, unless its range was set before. `None`
    /// when the message could not be rated, which leaves the range as it is.
    pub effort: Option<Effort>,
}

impl ChiefRating {
    /// The rating of `of`, with the tier and effort the table gives it.
    pub fn new(of: impl Into<Rates>, rated: Rated) -> Self {
        let (tier, effort) = match &rated {
            Rated::Answered { difficulty, .. } => {
                let (tier, effort) = difficulty.fit();
                (tier, Some(effort))
            }
            Rated::NotConnected | Rated::NoAnswer { .. } => (UNRATED, None),
        };
        Self {
            of: of.into(),
            rated,
            tier,
            effort,
        }
    }

    /// The rating the model gave, if it gave one.
    pub fn difficulty(&self) -> Option<Difficulty> {
        match self.rated {
            Rated::Answered { difficulty, .. } => Some(difficulty),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_tier_is_only_for_hard_and_very_hard_work_and_no_rating_is_mid_at_the_range() {
        let tiers: Vec<_> = Difficulty::ALL.iter().map(|d| d.fit()).collect();
        assert_eq!(
            tiers,
            [
                (Tier::Mid, Effort::Low),
                (Tier::Mid, Effort::Medium),
                (Tier::Top, Effort::High),
                (Tier::Top, Effort::Max),
            ]
        );
        let message = MessageId::from_u128(1);
        let unrated = ChiefRating::new(message, Rated::NotConnected);
        assert_eq!((unrated.tier, unrated.effort), (Tier::Mid, None));
        let failed = ChiefRating::new(
            message,
            Rated::NoAnswer {
                call: None,
                why: "late".into(),
            },
        );
        assert_eq!((failed.tier, failed.effort), (Tier::Mid, None));
    }

    /// A rating of the first message is stored as every earlier build stored it, and one of a
    /// task names the task in its place.
    #[test]
    fn a_rating_names_what_it_rates_flattened() {
        let of_message = ChiefRating::new(MessageId::from_u128(1), Rated::NotConnected);
        let json = serde_json::to_value(&of_message).unwrap();
        assert_eq!(json["message"], serde_json::json!(MessageId::from_u128(1)));
        assert!(json.get("task").is_none());
        let of_task = ChiefRating::new(TaskId::from_u128(2), Rated::NotConnected);
        let json = serde_json::to_value(&of_task).unwrap();
        assert_eq!(json["task"], serde_json::json!(TaskId::from_u128(2)));
        let back: ChiefRating = serde_json::from_value(json).unwrap();
        assert_eq!(back, of_task);
    }
}
