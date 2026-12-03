//! The one-off move to landings on main (decided by the owner, 2026-12-01). Under the build
//! before it, an accepted task merged into its lead's branch and reached main only when the
//! chief's report on the builder's task landed, so a project in use holds accepted work that is
//! not on main yet. For each such task, done or handed back to the agent that handed it on, this
//! squashes the task's own branch onto main through the landing guard, as an accept does now, and
//! lists for the builder each task it cannot land, with why: a conflict, the guard, or no branch
//! of its own. Run once, with
//! the daemon stopped, by the `land_accepted` example; delete it in the change after it has run.

use std::path::Path;

use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::task::TaskState;
use x100_store::Git;
use x100_store::git::Prepared;

use crate::branches;
use crate::tools::MergePlan;

/// What the transition did with one accepted task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transitioned {
    /// Its branch landed on main as `commit`.
    Landed {
        task: TaskId,
        code: String,
        title: String,
        commit: CommitId,
    },
    /// Main had its work already.
    OnMain {
        task: TaskId,
        code: String,
        title: String,
    },
    /// Left for the builder.
    Listed {
        task: TaskId,
        code: String,
        title: String,
        why: String,
    },
}

impl std::fmt::Display for Transitioned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Transitioned::Landed {
                code,
                title,
                commit,
                ..
            } => write!(
                f,
                "landed  {code} {title}: {}",
                &commit.0[..commit.0.len().min(10)]
            ),
            Transitioned::OnMain { code, title, .. } => write!(f, "on main {code} {title}"),
            Transitioned::Listed {
                code, title, why, ..
            } => write!(f, "LISTED  {code} {title}: {why}"),
        }
    }
}

/// The tasks with accepted work whose landing commit is not on main: those Done, and those handed
/// on whole whose worker's work merged into the hander's branch and which are back with the
/// hander to report. Those done first, oldest first, then the rest in the order they were opened.
fn waiting(state: &ProjectState, git: &Git) -> Vec<TaskId> {
    let Ok(main) = git.resolve("HEAD") else {
        return Vec::new();
    };
    let mut out: Vec<(bool, Option<x100_core::time::Timestamp>, usize, TaskId)> = state
        .tasks()
        .filter(|t| !matches!(t.state, TaskState::Cancelled(..)))
        .filter_map(|t| {
            let last = t.merges.last()?;
            let on_main = git.is_ancestor(last, &main).unwrap_or(false);
            (!on_main).then_some((t.done_at.is_none(), t.done_at, t.seq, t.task.id))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(.., t)| t).collect()
}

/// Lands, or lists, every accepted task whose work is not on main. `scratch` is where each
/// landing is made ready. Moves main in the repository `git` names; run it with the daemon
/// stopped.
pub fn land_accepted(state: &ProjectState, git: &Git, scratch: &Path) -> Vec<Transitioned> {
    waiting(state, git)
        .into_iter()
        .map(|t| land_one(state, git, scratch, t))
        .collect()
}

fn land_one(state: &ProjectState, git: &Git, scratch: &Path, task: TaskId) -> Transitioned {
    let rec = state.task(task).expect("a task listed from the state");
    let code = x100_core::task_search::number_of(state, task)
        .map_or_else(|| task.to_string(), x100_core::task::task_code);
    let title = rec.task.title.clone();
    let listed = |why: String| Transitioned::Listed {
        task,
        code: code.clone(),
        title: title.clone(),
        why,
    };
    // The branch of each agent that worked on it, as the log recorded them: the workers' first,
    // then the one of the agent holding it now, which handed it on and holds it again.
    let holder = rec.state.assignment().map(|a| a.assignee);
    let mut branches: Vec<AgentId> = state
        .task_branches(task)
        .filter(|b| b.status != x100_core::codebase::BranchStatus::Discarded)
        .map(|b| b.worker)
        .filter(|a| git.resolve(&branches::task_branch(*a, task)).is_ok())
        .collect();
    branches.sort_by_key(|a| Some(*a) == holder);
    branches.dedup();
    if branches.is_empty() {
        return listed(
            "it has no branch of its own: its work was done on an agent's own branch under an \
             earlier build, so it cannot be landed apart from other work"
                .into(),
        );
    }
    // A branch that conflicts or that the guard holds is passed over for the next, which holds
    // its work too when the agent holding the task merged it there; the task is listed only when
    // none lands.
    let mut landed = None;
    let mut failed: Vec<String> = Vec::new();
    for from in branches {
        let plan = MergePlan {
            task,
            by: from,
            from,
            builders: false,
        };
        let message = crate::merging::landing_message(state, &plan);
        let made = match branches::prepare(git, from, task, &message, scratch) {
            Ok(m) => m,
            Err(e) => {
                failed.push(e);
                continue;
            }
        };
        let (commit, base) = match made {
            Prepared::UpToDate { .. } => continue,
            Prepared::Conflict { detail, .. } => {
                failed.push(detail);
                continue;
            }
            Prepared::Ready { commit, base } => (commit, base),
        };
        match crate::guard::losses(git, state, task, &base, &commit) {
            Ok(l) if l.is_empty() => {}
            Ok(l) => {
                failed.push(crate::guard::words(state, task, &l));
                continue;
            }
            Err(e) => {
                failed.push(e);
                continue;
            }
        }
        if let Err(e) = branches::land(git, &commit, &base) {
            failed.push(e);
            continue;
        }
        landed = Some(commit);
    }
    if landed.is_none() && !failed.is_empty() {
        // Each branch's reason, its first line: a conflict's goes on with git's own words.
        let each: Vec<&str> = failed.iter().filter_map(|why| why.lines().next()).collect();
        return listed(each.join("; then "));
    }
    match landed {
        Some(commit) => Transitioned::Landed {
            task,
            code,
            title,
            commit,
        },
        None => Transitioned::OnMain { task, code, title },
    }
}
