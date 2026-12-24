use std::sync::Arc;

use x100_core::agent::{AgentState, Waiting};
use x100_core::event::ProjectEvent;
use x100_core::job::{Job, ProjectJob, ProjectRoutine};
use x100_core::run::{Lease, RetireReason};
use x100_core::time::Timestamp;

use crate::jobs;
use crate::store::blocking;

use super::{LiveState, Loop};

impl Loop {
    pub(super) fn merges(&self) {
        let underway = self.ctx.store.log.with_state(crate::merging::underway);
        for task in underway {
            tokio::spawn(crate::check::drive(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                task,
            ));
        }
    }

    pub(super) async fn after_merge(&mut self) {
        let ctx = Arc::clone(&self.ctx);
        let started = blocking(move || {
            let candidate = ctx.store.log.with_state(|s| {
                let r = &s.project()?.after_merge;
                let (merged, _) = r.merged.as_ref()?;
                let covered = r.covered.as_ref()?;
                (merged != covered).then(|| (merged.clone(), covered.clone()))
            });
            let covered_pair = match (candidate, ctx.git()) {
                (Some((merged, covered)), Some(git))
                    if git.is_ancestor(&merged, &covered).unwrap_or(false) =>
                {
                    Some((merged, covered))
                }
                _ => None,
            };
            ctx.commit(|s, clock| {
                let events = crate::after_merge::kick(s, clock, covered_pair.as_ref());
                let starts = events
                    .iter()
                    .any(|(_, e)| matches!(e, ProjectEvent::AfterMergeStarted(_)));
                (events, starts)
            })
        })
        .await;
        match started {
            Ok(true) => self.carry_after_merge(true),
            Ok(false) => {}
            Err(e) => eprintln!(
                "x100: project {} could not start its after-merge run: {e}",
                self.ctx.id
            ),
        }
    }

    pub(super) async fn run_after_merge(&mut self) -> Result<x100_core::git::CommitId, String> {
        let ctx = Arc::clone(&self.ctx);
        let head = blocking(move || {
            let git = ctx.git().ok_or("the project has no code folder yet")?;
            let head = git
                .resolve("HEAD")
                .map_err(|e| format!("main's commit cannot be read: {e}"))?;
            ctx.commit(|s, _| match crate::after_merge::by_hand(s, head.clone()) {
                Ok(events) => (events, Ok(head)),
                Err(why) => (Vec::new(), Err(why)),
            })
            .map_err(|e| e.to_string())?
        })
        .await?;
        self.carry_after_merge(true);
        Ok(head)
    }

    pub(super) fn carry_after_merge(&mut self, just_merged: bool) {
        if let Some(run) = self.ctx.store.log.with_state(crate::after_merge::Run::of) {
            self.after_merges.spawn(crate::after_merge::carry(
                Arc::clone(&self.shared),
                Arc::clone(&self.ctx),
                run,
                just_merged,
            ));
        }
    }

    pub(super) async fn end_warm_period(&mut self, lease: Lease) {
        let slot = self
            .pool
            .live
            .iter()
            .find(|(_, l)| l.lease == lease && l.state == LiveState::Warm)
            .map(|(s, _)| *s);
        let Some(slot) = slot else {
            return;
        };
        let keep_lead_open = self.ctx.store.log.with_state(|s| {
            s.project().is_some_and(|p| p.lead == slot.0)
                && !matches!(
                    s.agent(slot.0).map(|a| &a.state),
                    Some(AgentState::Waiting(Waiting::ForRoom(_)))
                )
                && x100_router::has_active_tasks(s)
        });
        if !keep_lead_open {
            self.end(slot, RetireReason::WarmTooLong, None).await;
        }
    }

    pub(super) async fn fired(&mut self, job: Job<ProjectJob>, at: Timestamp) {
        let done = job.clone();
        let shared = Arc::clone(&self.shared);
        self.commit(move |s, clock| {
            shared
                .daemon
                .with_state(|d| jobs::fired(s, d, clock, &done, at))
        })
        .await;
        match job.does {
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease }) => {
                self.end_warm_period(lease).await;
            }
            ProjectJob::Routine(ProjectRoutine::AfterMerge) => self.after_merge().await,
            ProjectJob::Routine(ProjectRoutine::RetryHeld { agent })
                if self.held.get(&agent).is_some_and(|h| h.job == job.id) =>
            {
                self.held.remove(&agent);
            }
            _ => {}
        }
    }
}
