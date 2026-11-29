//! Review before merge (R7) in the fold: the merge made ready for a task, the runs of the check
//! command, and where a task's merge stands, which the daemon goes by to carry it on and both
//! interfaces go by to show it.

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::ActionState;
use crate::comment::{Said, ThreadEntry};
use crate::fold::records::{ActionRecord, Approved, Candidate};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::git::CommitId;
use crate::id::TaskId;
use crate::party::Party;
use crate::review::{Approval, Carries, CheckCommand, CheckRun, MergeInto, Remade};
use crate::task::TaskState;
use crate::time::Timestamp;

/// Where an accepted task's merge stands, from the log alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeView<'a> {
    pub task: TaskId,
    pub into: MergeInto,
    /// The merge made ready, while it waits to land. `None` before it is made, and for a task
    /// an earlier build held, whose merge was never made ready.
    pub candidate: Option<&'a CommitId>,
    /// When the candidate was made ready: while it is checked, the check has held the merge
    /// since then.
    pub since: Option<Timestamp>,
    /// The merge action still open: held for the builder, or allowed or approved and landing.
    pub action: Option<&'a ActionRecord>,
    /// The check command in force, when it applies to this merge.
    pub check: Option<&'a CheckCommand>,
    /// The last run of that command on the candidate, or on another merge with the same files.
    pub checked: Option<&'a CheckRun>,
    /// The builder's approval, and the candidate it speaks for.
    pub approved: Option<&'a Approved>,
    /// What came of comparing the candidate, made again after an approval, with the change
    /// approved: set when this candidate is one.
    pub remade: Option<&'a Remade>,
}

/// What a task's merge waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeStage {
    /// It is to be made ready, or made again on a target that moved: the daemon's next step.
    Preparing,
    /// The check command runs, or is to run, on the candidate.
    Checking,
    /// The check could not run or ran past its limit: the builder decides.
    CheckStuck,
    /// It was approved, and the candidate is not the one the approval speaks for: made again on
    /// a target that moved since. Its change is to be compared with the one approved: the
    /// daemon's next step.
    Remade,
    /// The gate is to rule on it, the daemon's next step, or its ruling is not yet all folded.
    Ruling,
    /// It waits for the builder's review.
    Held,
    /// Allowed or approved, and landing.
    Landing,
}

impl MergeView<'_> {
    pub fn stage(&self) -> MergeStage {
        if let Some(a) = self.action
            && a.state == ActionState::Held
        {
            return MergeStage::Held;
        }
        let Some(candidate) = self.candidate else {
            return MergeStage::Preparing;
        };
        // An approval lets only the candidate it speaks for land: any other is compared first.
        if let Some(a) = self.action
            && a.state == ActionState::Approved
            && self.approved.is_none_or(|a| &a.speaks_for != candidate)
        {
            return MergeStage::Remade;
        }
        if self.check.is_some() {
            match self.checked.map(|r| &r.outcome) {
                None => return MergeStage::Checking,
                Some(o) if o.passed() => {}
                // A failing run sends the task back in the same append, so it is never left here;
                // if it were, the builder decides, rather than the check running again and again.
                Some(_) => return MergeStage::CheckStuck,
            }
        }
        match self.action.map(|a| a.state) {
            // The gate rules on a merge in the same append that proposes it, so the daemon never
            // sees it unruled. A client folds that append an event at a time, and between the
            // proposal and the ruling the merge is still being ruled on, not landing: it may yet
            // be held for the builder.
            None | Some(ActionState::Proposed | ActionState::Classified) => MergeStage::Ruling,
            Some(_) => MergeStage::Landing,
        }
    }
}

impl ProjectState {
    pub(super) fn merge_prepared(
        &mut self,
        s: Stamp,
        task: TaskId,
        commit: &CommitId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Task(task);
        let rec = self.tasks.get_mut(&task).ok_or(unknown(record))?;
        if !matches!(rec.state, TaskState::Promoting(..)) {
            return Err((Some(record), Corrupt::Unknown));
        }
        rec.candidate = Some(Candidate {
            commit: commit.clone(),
            at: s.seq,
            made: s.at,
        });
        ch.part(ProjectPart::Tasks).record(record);
        Ok(())
    }

    pub(super) fn merge_approved(
        &mut self,
        task: TaskId,
        approval: &Approval,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Task(task);
        let rec = self.tasks.get_mut(&task).ok_or(unknown(record))?;
        if !matches!(rec.state, TaskState::Promoting(..)) {
            return Err((Some(record), Corrupt::Unknown));
        }
        rec.approved = Some(Approved {
            approval: approval.clone(),
            speaks_for: approval.commit.clone(),
        });
        ch.part(ProjectPart::Tasks).record(record);
        Ok(())
    }

    pub(super) fn merge_remade(&mut self, s: Stamp, r: &Remade, ch: &mut Ch) -> Result<(), Fail> {
        let record = Record::Task(r.task);
        let rec = self.tasks.get_mut(&r.task).ok_or(unknown(record))?;
        if !matches!(rec.state, TaskState::Promoting(..)) {
            return Err((Some(record), Corrupt::Unknown));
        }
        match r.carries {
            Carries::Same => {
                if let Some(a) = &mut rec.approved {
                    a.speaks_for = r.commit.clone();
                }
            }
            Carries::Different | Carries::Unrecorded => rec.approved = None,
        }
        rec.thread.push(ThreadEntry {
            seq: s.seq,
            at: s.at,
            said: Said::Remade(r.clone()),
        });
        ch.part(ProjectPart::Tasks)
            .part(ProjectPart::HeldActions)
            .record(record);
        Ok(())
    }

    pub(super) fn checked(&mut self, s: Stamp, run: &CheckRun, ch: &mut Ch) -> Result<(), Fail> {
        let record = Record::Task(run.task);
        let rec = self.tasks.get_mut(&run.task).ok_or(unknown(record))?;
        rec.thread.push(ThreadEntry {
            seq: s.seq,
            at: s.at,
            said: Said::Check(run.clone()),
        });
        ch.part(ProjectPart::Tasks)
            .part(ProjectPart::HeldActions)
            .record(record);
        Ok(())
    }

    /// Where `task`'s merge stands, while it is Promoting.
    pub fn merge_of(&self, task: TaskId) -> Option<MergeView<'_>> {
        let rec = self.tasks.get(&task)?;
        let TaskState::Promoting(a, _) = &rec.state else {
            return None;
        };
        let into = match a.delegator {
            Party::Builder => MergeInto::Main,
            Party::Agent(_) => MergeInto::Branch,
        };
        let action = rec.merge.and_then(|id| self.actions.get(&id)).filter(|a| {
            matches!(
                a.state,
                ActionState::Proposed
                    | ActionState::Classified
                    | ActionState::Allowed
                    | ActionState::Held
                    | ActionState::Approved
            )
        });
        let check = self
            .project
            .as_ref()
            .and_then(|p| p.settings.review.check.as_ref())
            .filter(|c| c.gates.covers(into));
        let candidate = rec.candidate.as_ref().map(|c| &c.commit);
        let checked = match (check, &rec.candidate) {
            (Some(command), Some(c)) => check_of(&rec.thread, command, c),
            _ => None,
        };
        let remade = candidate.and_then(|c| {
            rec.thread.iter().rev().find_map(|e| match &e.said {
                Said::Remade(r) if &r.commit == c => Some(r),
                _ => None,
            })
        });
        Some(MergeView {
            task,
            into,
            candidate,
            since: rec.candidate.as_ref().map(|c| c.made),
            action,
            check,
            checked,
            approved: rec.approved.as_ref(),
            remade,
        })
    }

    /// A pass of `command` on a commit with tree `tree`, for the daemon, which reads a new
    /// candidate's tree from git before it runs the check.
    pub fn check_passed(&self, command: &CheckCommand, tree: &str) -> Option<&CheckRun> {
        self.tasks
            .values()
            .flat_map(|t| &t.thread)
            .find_map(|e| match &e.said {
                Said::Check(run)
                    if command.ran(run) && run.tree == tree && run.outcome.passed() =>
                {
                    Some(run)
                }
                _ => None,
            })
    }

    /// Tasks that are Promoting, in the order they were opened: the merges the daemon carries on
    /// when a project is attached or resumed.
    pub fn promoting(&self) -> Vec<TaskId> {
        let mut out: Vec<_> = self
            .tasks
            .values()
            .filter(|t| matches!(t.state, TaskState::Promoting(..)))
            .collect();
        out.sort_by_key(|t| t.seq);
        out.into_iter().map(|t| t.task.id).collect()
    }
}

/// The last run of `command` on the candidate since it was made ready. A pass taken over from an
/// earlier run on the same files is recorded as a run of its own.
fn check_of<'a>(
    thread: &'a [ThreadEntry],
    command: &CheckCommand,
    candidate: &Candidate,
) -> Option<&'a CheckRun> {
    thread
        .iter()
        .rev()
        .take_while(|e| e.seq > candidate.at)
        .find_map(|e| match &e.said {
            Said::Check(run) if command.ran(run) && run.commit == candidate.commit => Some(run),
            _ => None,
        })
}
