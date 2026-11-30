//! A report can own a review in each codebase it changed. The remote number is learned after
//! opening the review, so its durable local identity exists before the first network operation.
use serde::{Deserialize, Serialize};

use crate::event::Seq;
use crate::forge::{ForgeRepository, ReviewObservation, ReviewRefs, ReviewStatus};
use crate::git::CommitId;
use crate::id::{CodebaseId, PullRequestId, TaskId};
use crate::party::Party;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReviewedPair {
    pub head: CommitId,
    pub target: CommitId,
}

impl ReviewedPair {
    pub fn matches(&self, observation: &ReviewObservation) -> bool {
        self.head == observation.head && observation.target_tip.as_ref() == Some(&self.target)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSync {
    NotRequired,
    Pending,
    Conflict,
    Applied { tip: CommitId },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PullRequestPlan {
    pub id: PullRequestId,
    pub task: TaskId,
    pub codebase: CodebaseId,
    pub repository: ForgeRepository,
    pub refs: ReviewRefs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub id: PullRequestId,
    pub task: TaskId,
    pub codebase: CodebaseId,
    pub repository: ForgeRepository,
    pub refs: ReviewRefs,
    pub latest: Option<ReviewObservation>,
    pub revision: Seq,
    pub reviewed: Option<(Party, ReviewedPair)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_by_forge_actor: Option<String>,
    pub target_sync: TargetSync,
}

impl PullRequest {
    /// Timestamp changes alone advance the remote cursor without waking the team.
    pub fn material_change(&self, next: &ReviewObservation) -> bool {
        let Some(prev) = &self.latest else {
            return true;
        };
        prev.status != next.status
            || prev.head != next.head
            || prev.target_tip != next.target_tip
            || prev.diff != next.diff
            || prev.merge_commit != next.merge_commit
            || prev.title != next.title
            || prev.url != next.url
    }

    pub(crate) fn observe(
        &mut self,
        expected: Seq,
        seq: Seq,
        next: &ReviewObservation,
    ) -> Result<(), &'static str> {
        if self.revision != expected
            || self.repository != next.repository
            || self.refs != next.refs
            || next.number == 0
            || next
                .diff
                .as_ref()
                .is_some_and(|diff| diff.head != next.head)
        {
            return Err("review identity or revision changed");
        }
        if let Some(prev) = &self.latest {
            if prev.number != next.number || prev.updated_at > next.updated_at {
                return Err("review number changed or observation is stale");
            }
            if prev.status == ReviewStatus::Merged
                && (next.status != ReviewStatus::Merged
                    || prev.merge_commit.is_some() && prev.merge_commit != next.merge_commit)
            {
                return Err("a merged review cannot change its merge result");
            }
        }
        if self
            .reviewed
            .as_ref()
            .is_some_and(|(_, pair)| !pair.matches(next))
            || matches!(
                next.status,
                ReviewStatus::Draft
                    | ReviewStatus::Open
                    | ReviewStatus::ChangesRequested
                    | ReviewStatus::Closed
            )
        {
            self.reviewed = None;
            self.reviewed_by_forge_actor = None;
        }
        if next.status == ReviewStatus::Merged && self.target_sync == TargetSync::NotRequired {
            self.target_sync = TargetSync::Pending;
        }
        self.latest = Some(next.clone());
        self.revision = seq;
        Ok(())
    }
}
