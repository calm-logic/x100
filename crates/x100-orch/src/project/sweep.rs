use std::collections::BTreeSet;
use std::sync::Arc;

use x100_core::codebase::BranchStatus;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::party::Actor;
use x100_core::task::TaskState;

use super::{Loop, Slot};
use crate::branches;
use crate::sandbox::slot_suffix;
use crate::store::blocking;

impl Loop {
    pub(super) async fn adopt(&mut self) {
        self.commit(|s, clock| {
            let Some(git) = crate::ctx::git_of(s) else {
                return Vec::new();
            };
            branches::adopt(&git, s, clock)
                .into_iter()
                .map(|e| (Actor::Daemon, e))
                .collect()
        })
        .await;
    }

    pub(super) async fn sweep(&mut self) {
        self.tidy = true;
        let ctx = Arc::clone(&self.ctx);
        let project_dir = x100_store::project_dir(&self.shared.data_dir, self.ctx.id);
        let done: Vec<(AgentId, Option<TaskId>, Option<RunId>)> = blocking(move || {
            let git = ctx.git();
            let has_orch =
                |a, t| x100_sandbox::orchestration_dir(&project_dir, &slot_suffix(a, t)).exists();
            let has_worktree = |a, r: Option<RunId>| {
                r.zip(git.as_ref())
                    .is_some_and(|(r, g)| g.run_worktree_path(a, r).exists())
            };
            ctx.store.log.with_state(|s| {
                let running = |a| s.agent(a).is_some_and(|r| !r.processes.is_empty());
                let holds = |a, t: Option<TaskId>| {
                    s.agent(a)
                        .is_some_and(|r| t.is_some_and(|t| r.open_tasks.contains(&t)))
                };
                let open = |r: RunId| s.run(r).is_some_and(|r| r.is_open());
                let mut found: BTreeSet<(AgentId, Option<TaskId>, Option<RunId>)> = s
                    .branches()
                    .filter(|b| {
                        b.status != BranchStatus::Active
                            && !running(b.worker)
                            && !holds(b.worker, b.task)
                            && (b.task.is_some() || !open(b.run))
                    })
                    .map(|b| (b.worker, b.task, Some(b.run)))
                    .filter(|&(a, t, r)| has_worktree(a, r) || has_orch(a, t))
                    .collect();
                for r in s
                    .runs()
                    .filter(|r| r.run.purpose == x100_core::run::RunPurpose::Review && !r.is_open())
                {
                    let (a, t, run) = (r.run.agent, r.run.task, Some(r.run.id));
                    if t.is_some() && !running(a) && (has_worktree(a, run) || has_orch(a, t)) {
                        found.insert((a, t, run));
                    }
                }
                for record in s.tasks() {
                    let assignee = match &record.state {
                        TaskState::Done(a, _) => Some(a.assignee),
                        TaskState::Cancelled(Some(a), _) => Some(a.assignee),
                        _ => None,
                    };
                    let t = Some(record.task.id);
                    if let Some(a) = assignee
                        && !running(a)
                        && !holds(a, t)
                        && has_orch(a, t)
                    {
                        let run = s.task_run(a, record.task.id).map(|r| r.run.id);
                        found.insert((a, t, run));
                    }
                }
                found.into_iter().collect()
            })
        })
        .await;
        let now = self.ctx.clock.now();
        self.pool.resumable.retain(|_, kept| !kept.expired(now));
        for (agent, task, run) in done {
            let slot: Slot = (agent, task);
            if self.pool.live.contains_key(&slot) || self.pool.running.values().any(|s| *s == slot)
            {
                continue;
            }
            let files = self
                .pool
                .resumable
                .get(&slot)
                .and_then(|r| r.files_on_disk());
            self.shared
                .sandboxes
                .destroy_slot(self.ctx.id, agent, task)
                .await;
            if files.is_some_and(|dir| !dir.exists()) {
                self.pool.resumable.remove(&slot);
            }
            let ctx = Arc::clone(&self.ctx);
            let removed = blocking(move || match (ctx.git(), run) {
                (Some(git), Some(run)) => branches::remove_run_worktree(&git, agent, run),
                _ => Ok(()),
            })
            .await;
            if let Err(e) = removed {
                eprintln!("x100: {e}");
            }
        }
    }
}
