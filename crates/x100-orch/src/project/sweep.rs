//! The disk a done task took: its worktree, with its build output, and the sandbox over it go once
//! the task's branch is merged or discarded and no driver works in it. The branch stays, for the
//! merges above it.

use std::sync::Arc;

use x100_core::codebase::BranchStatus;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::Actor;

use super::{Loop, Slot};
use crate::branches;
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

    /// Removes the worktree of each task whose branch is merged or discarded and that no driver
    /// works in, with the sandbox over it, once its agent runs no process.
    pub(super) async fn sweep(&mut self) {
        let ctx = Arc::clone(&self.ctx);
        let done: Vec<(AgentId, TaskId)> = blocking(move || {
            let Some(git) = ctx.git() else {
                return Vec::new();
            };
            ctx.store.log.with_state(|s| {
                // A process the agent runs, a server say, may read its build output, so its
                // worktrees stay while one runs.
                let running = |a| s.agent(a).is_some_and(|r| !r.processes.is_empty());
                // A task whose branch merged can come back to it, sent back or handed on to it
                // again; its worktree, made again on the branch, stays while it holds the task.
                let holds = |a, t| s.agent(a).is_some_and(|r| r.open_tasks.contains(&t));
                s.branches()
                    .filter(|b| {
                        b.status != BranchStatus::Active
                            && !running(b.worker)
                            && !holds(b.worker, b.task)
                    })
                    .map(|b| (b.worker, b.task))
                    .filter(|(a, t)| git.task_worktree_path(*a, *t).exists())
                    .collect()
            })
        })
        .await;
        for (agent, task) in done {
            let slot: Slot = (agent, Some(task));
            if self.live.contains_key(&slot) || self.running.values().any(|s| *s == slot) {
                continue;
            }
            self.resumable.remove(&slot);
            // It runs no process, so the sandbox has nothing left to end.
            self.shared.sandboxes.destroy_slot(agent, Some(task)).await;
            let ctx = Arc::clone(&self.ctx);
            let removed = blocking(move || match ctx.git() {
                Some(git) => branches::remove_task_worktree(&git, agent, task),
                None => Ok(()),
            })
            .await;
            if let Err(e) = removed {
                eprintln!("x100: {e}");
            }
        }
    }
}
