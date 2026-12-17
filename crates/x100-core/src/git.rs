use serde::{Deserialize, Serialize};

use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommitId(pub String);

impl CommitId {
    pub fn may_be_short(name: &str) -> bool {
        (7..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    pub fn is_full(&self) -> bool {
        matches!(self.0.len(), 40 | 64)
            && self
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSummary {
    pub commit: CommitId,
    pub parents: Vec<CommitId>,
    pub author: String,
    pub at: Timestamp,
    pub subject: String,
}

pub const HISTORY_PAGE: u32 = 50;
pub const SUBJECT_CHARS: usize = 300;
pub const MESSAGE_CHARS: usize = 16 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_lowercase_object_id_names_a_commit() {
        for id in ["a".repeat(40), "0".repeat(64)] {
            assert!(CommitId(id.clone()).is_full(), "{id}");
        }
        for id in [
            String::new(),
            "HEAD".into(),
            "a".repeat(39),
            "A".repeat(40),
            format!("{}^", "a".repeat(39)),
            format!("--{}", "a".repeat(38)),
        ] {
            assert!(!CommitId(id.clone()).is_full(), "{id}");
        }
    }
}
