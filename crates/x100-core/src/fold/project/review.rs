use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::ActionState;
use crate::comment::{Said, ThreadEntry};
use crate::fold::records::{ActionRecord, Approved, Candidate};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::git::CommitId;
use crate::id::TaskId;
use crate::review::{Approval, Carries, CheckCommand, CheckRun, Remade};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeView<'a> {
    pub task: TaskId,
    pub candidate: Option<&'a CommitId>,
    pub since: Option<Timestamp>,
    pub action: Option<&'a ActionRecord>,
    pub check: Option<&'a CheckCommand>,
    pub checked: Option<&'a CheckRun>,
    pub approved: Option<&'a Approved>,
    pub remade: Option<&'a Remade>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeStage {
    Preparing,
    Checking,
    CheckStuck,
    Remade,
    Ruling,
    Held,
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
                Some(_) => return MergeStage::CheckStuck,
            }
        }
        match self.action.map(|a| a.state) {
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
        if !rec.state.approved() {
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
        if !rec.state.approved() {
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
        if !rec.state.approved() {
            return Err((Some(record), Corrupt::Unknown));
        }
        match r.carries {
            Carries::Same => {
                if let Some(a) = &mut rec.approved {
                    a.speaks_for = r.commit.clone();
                }
            }
            Carries::Different => rec.approved = None,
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

    pub fn merge_of(&self, task: TaskId) -> Option<MergeView<'_>> {
        let rec = self.tasks.get(&task)?;
        if !rec.state.approved() {
            return None;
        }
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
            .and_then(|p| p.settings.review.check.as_ref());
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
            candidate,
            since: rec.candidate.as_ref().map(|c| c.made),
            action,
            check,
            checked,
            approved: rec.approved.as_ref(),
            remade,
        })
    }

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

    pub fn promoting(&self) -> Vec<TaskId> {
        let mut out: Vec<_> = self.tasks.values().filter(|t| t.state.approved()).collect();
        out.sort_by_key(|t| t.seq);
        out.into_iter().map(|t| t.task.id).collect()
    }
}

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
