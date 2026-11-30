use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::comment::{Said, ThreadEntry};
use crate::event::Seq;
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::forge::{ReviewObservation, ReviewStatus};
use crate::id::{PullRequestId, TaskId};
use crate::party::Actor;
use crate::pull_request::{PullRequest, PullRequestPlan, TargetSync};

fn invalid(id: PullRequestId, reason: &str) -> Fail {
    (
        Some(Record::PullRequest(id)),
        Corrupt::InvalidPullRequest(reason.into()),
    )
}

fn daemon(s: Stamp, id: PullRequestId) -> Result<(), Fail> {
    if s.by == Actor::Daemon {
        Ok(())
    } else {
        Err(invalid(id, "only the daemon records forge operations"))
    }
}

impl ProjectState {
    pub fn pull_request(&self, id: PullRequestId) -> Option<&PullRequest> {
        self.pull_requests.get(&id)
    }

    pub fn pull_requests(&self) -> impl Iterator<Item = &PullRequest> {
        self.pull_requests.values()
    }

    pub fn pull_requests_for(&self, task: TaskId) -> impl Iterator<Item = &PullRequest> {
        self.pull_requests().filter(move |r| r.task == task)
    }

    pub(super) fn plan_pull_request(
        &mut self,
        s: Stamp,
        plan: &PullRequestPlan,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        daemon(s, plan.id)?;
        self.task(plan.task)
            .ok_or(unknown(Record::Task(plan.task)))?;
        self.codebase(plan.codebase)
            .ok_or(unknown(Record::Codebase(plan.codebase)))?;
        if self.pull_requests.contains_key(&plan.id)
            || self.pull_requests_for(plan.task).any(|r| {
                r.codebase == plan.codebase
                    && r.repository == plan.repository
                    && r.refs == plan.refs
            })
        {
            return Err((Some(Record::PullRequest(plan.id)), Corrupt::Duplicate));
        }
        if plan.refs.head.is_empty()
            || plan.refs.target.is_empty()
            || plan.refs.head == plan.refs.target
        {
            return Err(invalid(
                plan.id,
                "review needs distinct source and target branches",
            ));
        }
        self.pull_requests.insert(
            plan.id,
            PullRequest {
                id: plan.id,
                task: plan.task,
                codebase: plan.codebase,
                repository: plan.repository.clone(),
                refs: plan.refs.clone(),
                revision: s.seq,
                latest: None,
                reviewed: None,
                target_sync: TargetSync::NotRequired,
            },
        );
        ch.part(ProjectPart::Tasks)
            .record(Record::PullRequest(plan.id))
            .record(Record::Task(plan.task));
        Ok(())
    }

    pub(super) fn observe_pull_request(
        &mut self,
        s: Stamp,
        id: PullRequestId,
        expected: Seq,
        observation: &ReviewObservation,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        daemon(s, id)?;
        if self.pull_requests().any(|r| {
            r.id != id
                && r.repository == observation.repository
                && r.latest
                    .as_ref()
                    .is_some_and(|other| other.number == observation.number)
        }) {
            return Err(invalid(
                id,
                "review number already belongs to another record",
            ));
        }
        let record = Record::PullRequest(id);
        let r = self.pull_requests.get_mut(&id).ok_or(unknown(record))?;
        let changed = r.material_change(observation);
        r.observe(expected, s.seq, observation)
            .map_err(|e| invalid(id, e))?;
        if changed {
            self.tasks
                .get_mut(&r.task)
                .expect("planned review has a task")
                .thread
                .push(ThreadEntry {
                    seq: s.seq,
                    at: s.at,
                    said: Said::PullRequest {
                        pull_request: id,
                        number: observation.number,
                        status: observation.status,
                        head: observation.head.clone(),
                        target: observation.target_tip.clone(),
                    },
                });
        }
        ch.part(ProjectPart::Tasks)
            .record(record)
            .record(Record::Task(r.task));
        Ok(())
    }

    pub(super) fn sync_pull_request(
        &mut self,
        s: Stamp,
        id: PullRequestId,
        expected: Seq,
        sync: &TargetSync,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        daemon(s, id)?;
        let record = Record::PullRequest(id);
        let r = self.pull_requests.get_mut(&id).ok_or(unknown(record))?;
        if r.revision != expected
            || !matches!(r.target_sync, TargetSync::Pending | TargetSync::Conflict)
            || !r.latest.as_ref().is_some_and(|o| {
                o.status == ReviewStatus::Merged
                    && (!matches!(sync, TargetSync::Applied { .. }) || o.merge_commit.is_some())
            })
            || !matches!(sync, TargetSync::Conflict | TargetSync::Applied { .. })
        {
            return Err(invalid(id, "target sync needs the current pending merge"));
        }
        r.target_sync = sync.clone();
        r.revision = s.seq;
        ch.part(ProjectPart::Tasks)
            .record(record)
            .record(Record::Task(r.task));
        Ok(())
    }
}
