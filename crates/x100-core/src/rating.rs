use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::harness::Tier;
use crate::id::{MessageId, OneOffCallId, TaskId};
use crate::money::Percent;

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

    pub fn fit(self) -> (Tier, Effort) {
        match self {
            Difficulty::Easy => (Tier::Mid, Effort::Low),
            Difficulty::Medium => (Tier::Mid, Effort::Medium),
            Difficulty::Hard => (Tier::Top, Effort::High),
            Difficulty::VeryHard => (Tier::Top, Effort::Max),
        }
    }
}

pub(crate) const UNRATED: Tier = Tier::Mid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rated {
    Answered {
        call: OneOffCallId,
        difficulty: Difficulty,
        confidence: Percent,
    },
    NotConnected,
    NoAnswer {
        call: Option<OneOffCallId>,
        why: String,
    },
}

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChiefRating {
    #[serde(flatten)]
    pub of: Rates,
    pub rated: Rated,
    pub tier: Tier,
    pub effort: Option<Effort>,
}

impl ChiefRating {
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
