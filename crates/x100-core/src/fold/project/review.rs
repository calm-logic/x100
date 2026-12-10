use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::ActionState;
use crate::comment::{Said, ThreadEntry};
use crate::fold::records::{ActionRecord, Approved, Candidate, RunRecord, TaskRecord};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::git::CommitId;
use crate::id::{AgentId, TaskId};
use crate::review::{Approval, Carries, CheckCommand, CheckRun, MergeKey, Remade};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeView<'a> {
    pub key: MergeKey,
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
    fn accepted_task(&mut self, key: MergeKey) -> Result<(Record, &mut TaskRecord), Fail> {
        let record = key.task.map_or(Record::Run(key.run), Record::Task);
        let rec = key
            .task
            .and_then(|t| self.tasks.get_mut(&t))
            .ok_or(unknown(record))?;
        if !rec.state.approved() {
            return Err((Some(record), Corrupt::Unknown));
        }
        Ok((record, rec))
    }

    pub(super) fn merge_prepared(
        &mut self,
        s: Stamp,
        key: MergeKey,
        commit: &CommitId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let (record, rec) = self.accepted_task(key)?;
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
        key: MergeKey,
        approval: &Approval,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let (record, rec) = self.accepted_task(key)?;
        rec.approved = Some(Approved {
            approval: approval.clone(),
            speaks_for: approval.commit.clone(),
        });
        ch.part(ProjectPart::Tasks).record(record);
        Ok(())
    }

    pub(super) fn merge_remade(&mut self, s: Stamp, r: &Remade, ch: &mut Ch) -> Result<(), Fail> {
        let (record, rec) = self.accepted_task(r.key())?;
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
        let record = run.task.map_or(Record::Run(run.run), Record::Task);
        let rec = run
            .task
            .and_then(|t| self.tasks.get_mut(&t))
            .ok_or(unknown(record))?;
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

    pub fn merge_of(&self, key: MergeKey) -> Option<MergeView<'_>> {
        let rec = self.tasks.get(&key.task?)?;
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
            key,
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

    pub fn promoting(&self) -> Vec<MergeKey> {
        let mut out: Vec<_> = self.tasks.values().filter(|t| t.state.approved()).collect();
        out.sort_by_key(|t| t.seq);
        out.into_iter()
            .filter_map(|t| self.merge_key(t.task.id))
            .collect()
    }

    pub fn task_merge(&self, task: TaskId) -> Option<MergeView<'_>> {
        self.merge_of(self.merge_key(task)?)
    }

    pub fn merge_key(&self, task: TaskId) -> Option<MergeKey> {
        let from = self.tasks.get(&task)?.state.assignment()?.assignee;
        let run = self.task_run(from, task)?.run.id;
        Some(MergeKey {
            run,
            task: Some(task),
        })
    }

    pub fn task_run(&self, agent: AgentId, task: TaskId) -> Option<&RunRecord> {
        let bound = self.run_task(agent, Some(task));
        self.newest_run(agent, |r| {
            r.run.task == bound && r.run.purpose != crate::run::RunPurpose::Review
        })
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
