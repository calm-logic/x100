//! The disk a done task took: its worktree, with its build output, and the sandbox over it go once
//! the task's branch is merged or discarded and no driver works in it. The branch stays, for the
//! merges above it.

use std::collections::BTreeSet;
use std::sync::Arc;

use x100_core::codebase::BranchStatus;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::Actor;
use x100_core::task::TaskState;

use super::{Loop, Slot};
use crate::branches;
use crate::sandbox::slot_suffix;
use crate::store::blocking;

impl Loop {
    /// Moves what each lead and worker kept on one branch for all its tasks, under an earlier
    /// build, onto a branch per task, as [`branches::adopt`] says. Before any driver starts.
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
        let ctx = Arc::clone(&self.ctx);
        let project_dir = x100_store::project_dir(&self.shared.data_dir, self.ctx.id);
        let done: Vec<(AgentId, TaskId)> = blocking(move || {
            let git = ctx.git();
            let has_orch = |a, t| {
                x100_sandbox::orchestration_dir(&project_dir, &slot_suffix(a, Some(t))).exists()
            };
            let has_worktree = |a, t| {
                git.as_ref()
                    .is_some_and(|g| g.task_worktree_path(a, t).exists())
            };
            ctx.store.log.with_state(|s| {
                let running = |a| s.agent(a).is_some_and(|r| !r.processes.is_empty());
                let holds = |a, t| s.agent(a).is_some_and(|r| r.open_tasks.contains(&t));
                let mut pairs: BTreeSet<(AgentId, TaskId)> = s
                    .branches()
                    .filter(|b| {
                        b.status != BranchStatus::Active
                            && !running(b.worker)
                            && !holds(b.worker, b.task)
                    })
                    .map(|b| (b.worker, b.task))
                    .filter(|&(a, t)| has_worktree(a, t) || has_orch(a, t))
                    .collect();
                for record in s.tasks() {
                    let assignee = match &record.state {
                        TaskState::Done(a, _) => Some(a.assignee),
                        TaskState::Cancelled(Some(a), _) => Some(a.assignee),
                        _ => None,
                    };
                    if let Some(a) = assignee
                        && !running(a)
                        && !holds(a, record.task.id)
                        && has_orch(a, record.task.id)
                    {
                        pairs.insert((a, record.task.id));
                    }
                }
                pairs.into_iter().collect()
            })
        })
        .await;
        for (agent, task) in done {
            let slot: Slot = (agent, Some(task));
            if self.live.contains_key(&slot) || self.running.values().any(|s| *s == slot) {
                continue;
            }
            self.resumable.remove(&slot);
            self.shared
                .sandboxes
                .destroy_slot(self.ctx.id, agent, Some(task))
                .await;
            let ctx = Arc::clone(&self.ctx);
            let removed = blocking(move || match ctx.git() {
                Some(git) if git.task_worktree_path(agent, task).exists() => {
                    branches::remove_task_worktree(&git, agent, task)
                }
                _ => Ok(()),
            })
            .await;
            if let Err(e) = removed {
                eprintln!("x100: {e}");
            }
        }
    }
}
