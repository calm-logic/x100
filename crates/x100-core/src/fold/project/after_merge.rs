//! The after-merge command's runs, and the merges into main that call for them.

use super::{Ch, ProjectPart, ProjectState};
use crate::after_merge::{AfterMergeEnd, AfterMergeOutcome, AfterMergeStart};
use crate::fold::{Corrupt, Fail};
use crate::git::CommitId;
use crate::id::TaskId;
use crate::time::Timestamp;

impl ProjectState {
    /// A task's merge landed. Every accepted task lands on main, whoever accepted it, so every
    /// merge is one the after-merge command follows; a parent's close records the commit main
    /// was already at.
    pub(super) fn merged(&mut self, at: Timestamp, _task: TaskId, commit: &CommitId) {
        if let Some(p) = self.project.as_mut() {
            p.after_merge.merged = Some((commit.clone(), at));
        }
    }

    pub(super) fn after_merge_started(
        &mut self,
        at: Timestamp,
        start: &AfterMergeStart,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = &mut self.project_mut()?.after_merge;
        if record.running.is_some() {
            return Err((None, Corrupt::AfterMergeRunning));
        }
        record.covered = Some(start.commit.clone());
        record.running = Some((start.clone(), at));
        ch.part(ProjectPart::Settings).part(ProjectPart::Log);
        Ok(())
    }

    pub(super) fn after_merge_finished(
        &mut self,
        at: Timestamp,
        commit: &CommitId,
        outcome: &AfterMergeOutcome,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = &mut self.project_mut()?.after_merge;
        let Some((start, _)) = record.running.take() else {
            return Err((None, Corrupt::AfterMergeNotRunning));
        };
        if start.commit != *commit {
            return Err((None, Corrupt::AfterMergeNotRunning));
        }
        // Nothing is known of a lost run, so its main is still owed one.
        if matches!(outcome, AfterMergeOutcome::Lost { .. }) {
            record.covered = None;
        }
        let end = AfterMergeEnd {
            commit: commit.clone(),
            outcome: outcome.clone(),
            at,
        };
        record.failing = (!outcome.passed()).then(|| end.clone());
        record.last = Some(end);
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Log)
            .part(ProjectPart::Sidebar);
        Ok(())
    }
}
