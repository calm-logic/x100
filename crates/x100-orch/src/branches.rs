//! Agents' branches. A lead or a worker works on each task in a worktree of its own
//! ([`Git::task_worktree_path`]), on the branch `x100/<agent>-<task>` ([`task_branch`]), the
//! task's feature branch. It starts from main and takes main in with an ordinary merge whenever
//! the task reaches the agent again: a send-back, a landing that failed, a reopening. The
//! delegator's accept squashes it onto main as one commit for the task (`merging`): there is no
//! branch between a task and main. Its worktree goes once the task is done and no driver works in
//! it; the branch stays, with its own history.
//!
//! An agent's own worktree, on `x100/<agent>`, is for what reaches it on no task. It starts from
//! main and takes main in at each turn. Nothing on it lands: only a task's branch does. The chief
//! works only in its own worktree, which the daemon never commits, so nothing it changes itself
//! reaches the project.
//!
//! These block on git, so they run on a blocking thread.

use std::path::{Path, PathBuf};

use x100_core::agent::Position;
use x100_core::codebase::{Branch, BranchStatus, CommitRecord};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, BranchId, CodebaseId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::TaskState;
use x100_core::time::Clock;
use x100_store::Git;
use x100_store::git::{ChangeKind, Landed, MergeOutcome, Prepared};

use crate::ids::new_id;

pub(crate) fn branch(agent: AgentId) -> String {
    format!("x100/{agent}")
}

/// The feature branch of a lead's or a worker's work on one task. Named for the agent as well as
/// the task, so a task handed on between two agents has a branch for each, and each lands its
/// own work.
pub(crate) fn task_branch(agent: AgentId, task: TaskId) -> String {
    format!("x100/{agent}-{task}")
}

/// Working directory for a driver: task worktree when `task` is set, otherwise agent worktree.
pub(crate) fn worktree_dir(git: &Git, agent: AgentId, task: Option<TaskId>) -> PathBuf {
    match task {
        Some(t) => git.task_worktree_path(agent, t),
        None => git.worktree_path(agent),
    }
}

/// Whether the agent hands all of its work out to agents below it: only the project lead, which works
/// on no task of its own, so nothing it changes lands. Other managers are encouraged to delegate
/// in prompts but may change code on a task they hold, which lands as any task's does.
pub(crate) fn hands_out(state: &ProjectState, agent: AgentId) -> bool {
    state
        .project()
        .and_then(|p| p.team.position(agent))
        .is_some_and(|p| matches!(p, Position::Ceo { .. }))
}

/// Commits everything in the agent's worktree to its branch, if it has a worktree and anything to
/// commit. Called when the agent is between turns or blocked on the tool call that needs it, so
/// nothing writes to the worktree meanwhile. Never for the chief, whose worktree holds nothing
/// that lands.
pub(crate) fn commit(git: &Git, agent: AgentId) -> Result<(), String> {
    let dir = git.worktree_path(agent);
    if !dir.exists() {
        return Ok(());
    }
    refuse_undoing(git, &dir)?;
    git.commit(&dir, &format!("x100: work of {agent}"))
        .map(drop)
        .map_err(|e| format!("could not commit {agent}'s work: {e}"))
}

/// Refuses a commit of the worktree at `dir` that would undo work merged into its branch, saying
/// which files and merges, and how to keep the work or undo it on purpose. A commit by the daemon
/// is no one's decision, so it must never be the one that throws merged work away (T-091).
fn refuse_undoing(git: &Git, dir: &Path) -> Result<(), String> {
    let undone = undoing(git, dir)?;
    if undone.is_empty() {
        return Ok(());
    }
    let mut by_merge: Vec<(&CommitId, &str, Vec<&str>)> = Vec::new();
    for u in &undone {
        match by_merge.iter_mut().find(|(m, ..)| *m == &u.merge) {
            Some((_, _, files)) => files.push(&u.path),
            None => by_merge.push((&u.merge, &u.subject, vec![&u.path])),
        }
    }
    let each: Vec<String> = by_merge
        .iter()
        .map(|(m, subject, files)| {
            let short: String = m.0.chars().take(8).collect();
            format!("{} as before {short} ({subject})", files.join(", "))
        })
        .collect();
    let paths: Vec<&str> = undone.iter().map(|u| u.path.as_str()).collect();
    Err(format!(
        "your working directory puts back files as they were before work merged into your \
         branch, so committing it would undo that work: {}. Nothing was committed. To keep the \
         merged work, run `git checkout HEAD -- {}`. If undoing it is what you mean, commit that \
         yourself with `git commit`, saying why in its message.",
        each.join("; "),
        paths.join(" ")
    ))
}

/// What committing the worktree at `dir` now would undo of the merges into its branch.
fn undoing(git: &Git, dir: &Path) -> Result<Vec<x100_store::git::Undone>, String> {
    git.undone_merges(dir)
        .map_err(|e| format!("could not check the commit: {e}"))
}

/// Commits everything in a task's worktree to its task branch, returning a first-class
/// [`CommitRecord`] when a new commit was made.
pub(crate) fn commit_task(
    git: &Git,
    agent: AgentId,
    task: TaskId,
    branch_id: Option<BranchId>,
    clock: &dyn Clock,
) -> Result<Option<CommitRecord>, String> {
    let dir = git.task_worktree_path(agent, task);
    if !dir.exists() {
        return Ok(None);
    }
    refuse_undoing(git, &dir)?;
    let message = format!("x100: work of {agent} on {task}");
    let hash = git
        .commit(&dir, &message)
        .map_err(|e| format!("could not commit {agent}'s work on {task}: {e}"))?;
    Ok(hash.map(|hash| CommitRecord {
        hash,
        codebase: CodebaseId::primary(),
        branch: branch_id,
        task: Some(task),
        worker: agent,
        message,
        at: clock.now(),
    }))
}

/// Makes sure the agent's worktree for a task ([`Git::task_worktree_path`]) exists on its
/// branch [`task_branch`], and emits `BranchCreated` when the branch is new. A new branch starts
/// from main, or, for a task reassigned to the agent, from the branch of the agent it was
/// reassigned from (`taken_over`), so the work goes on where it was left. When `refresh`, as when the task reaches the agent again, what the worktree has is
/// committed and main is merged in, so the work goes on from main as it is. A worktree removed
/// while its branch stays is made again on that branch.
pub(crate) fn ready_task(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    task: TaskId,
    refresh: Option<Option<BranchId>>,
    taken_over: Option<AgentId>,
    clock: &dyn Clock,
) -> Result<Ready, String> {
    let Some(git) = git else {
        return std::fs::create_dir_all(scratch)
            .map(|()| Ready::default())
            .map_err(|e| format!("could not make the scratch directory: {e}"));
    };
    let path = git.task_worktree_path(agent, task);
    let mut ready = Ready::default();
    let name = task_branch(agent, task);
    if path.exists() {
        if let Some(note) = git
            .unresolved_head(&path, &name)
            .map_err(|e| e.to_string())?
        {
            ready.notes.push(note);
            return Ok(ready);
        }
    } else if git.resolve(&name).is_ok() {
        git.create_task_worktree(agent, task, &name, &name)
            .map_err(|e| format!("could not make the task worktree again: {e}"))?;
        tell_socket_room(&path);
    } else {
        let base = match taken_over.map(|from| task_branch(from, task)) {
            Some(theirs) if git.resolve(&theirs).is_ok() => theirs,
            _ => main_branch(git)?,
        };
        ready
            .events
            .push(new_task_branch(git, agent, task, &base, clock)?);
        tell_socket_room(&path);
        return Ok(ready);
    }
    if let Some(branch_id) = refresh {
        match commit_task(git, agent, task, branch_id, clock) {
            Ok(Some(rec)) => {
                if let Some(b) = branch_id {
                    ready.events.push(ProjectEvent::BranchUpdated {
                        branch: b,
                        head: rec.hash.clone(),
                        status: None,
                    });
                }
                ready.events.push(ProjectEvent::CommitRecorded(rec));
            }
            Ok(None) => {}
            Err(e) => {
                ready.notes.push(format!(
                    "Your branch did not take main's latest work, as what your working directory \
                     has could not be committed first: {e}"
                ));
                return Ok(ready);
            }
        }
        take_main(git, &path, &name, agent, &mut ready)?;
    }
    Ok(ready)
}

/// Merges main into the branch checked out at `dir`, and says what came of it.
fn take_main(
    git: &Git,
    dir: &Path,
    name: &str,
    agent: AgentId,
    ready: &mut Ready,
) -> Result<(), String> {
    let main = main_branch(git)?;
    match git.merge(dir, &main) {
        Ok(MergeOutcome::Conflict { files, .. }) => ready.notes.push(format!(
            "Your branch could not take the latest work from {main}: it conflicts in {}. Bring \
             it in yourself with `git merge {main}`, resolve the conflicts and commit, so your \
             work lands cleanly.",
            files.join(", ")
        )),
        Ok(MergeOutcome::Merged { .. }) => ready.events.push(ProjectEvent::BranchRefreshed {
            agent,
            from: Party::Builder,
            commit: head_of(git, name)?,
        }),
        Ok(MergeOutcome::UpToDate) => {}
        Err(e) => ready.notes.push(format!(
            "Your branch could not take {main}'s latest work: {e}"
        )),
    }
    Ok(())
}

/// Tells the builder, in the daemon's output, when `worktree`, just made, is too deep for a
/// test's socket under it: binding one fails with an error that does not say why. Said once,
/// when the worktree is made, and nothing is refused. Not put in the agent's turn, whose input
/// stays what its delegator and the builder said.
fn tell_socket_room(worktree: &Path) {
    if let Some(why) = x100_store::git::socket_room(worktree) {
        eprintln!("x100: {why}");
    }
}

/// Makes the agent's branch and worktree for `task` from `base`, and says so.
fn new_task_branch(
    git: &Git,
    agent: AgentId,
    task: TaskId,
    base: &str,
    clock: &dyn Clock,
) -> Result<ProjectEvent, String> {
    let name = task_branch(agent, task);
    let base_commit = head_of(git, base)?;
    git.create_task_worktree(agent, task, &name, base)
        .map_err(|e| format!("could not create the task worktree: {e}"))?;
    Ok(branch_created(agent, task, base_commit, clock))
}

/// `BranchCreated` for `agent`'s branch for `task`, starting at `base`.
fn branch_created(agent: AgentId, task: TaskId, base: CommitId, clock: &dyn Clock) -> ProjectEvent {
    ProjectEvent::BranchCreated(Branch {
        id: new_id(clock, BranchId::new),
        codebase: CodebaseId::primary(),
        task,
        worker: agent,
        head: base.clone(),
        name: task_branch(agent, task),
        base,
        status: BranchStatus::Active,
    })
}

/// What `agent`'s work on `task` lands on once accepted, as git names it, for the agent to
/// compare its own work against: the project's main branch. `None` for a task the builder gave,
/// whose work lands through the tasks under it, and for a task `agent` never held.
pub(crate) fn merge_target(
    git: &Git,
    state: &ProjectState,
    agent: AgentId,
    task: TaskId,
) -> Option<String> {
    let held = state
        .task(task)?
        .state
        .assignment()?
        .chain()
        .find(|a| a.assignee == agent)?;
    match held.delegator {
        Party::Agent(_) => main_branch(git).ok(),
        Party::Builder => None,
    }
}

/// Squashes `from`'s branch for `task` onto main in a worktree of its own under `scratch`, as one
/// commit with `message`, so nothing moves until it lands. A task with no branch of `from`'s, as
/// the chief's, has nothing to land: main is up to date with it. A conflict is a result, stated
/// as git found it.
pub(crate) fn prepare(
    git: &Git,
    from: AgentId,
    task: TaskId,
    message: &str,
    scratch: &Path,
) -> Result<Prepared, String> {
    let from_rev = task_branch(from, task);
    if git.resolve(&from_rev).is_err() {
        return main_head(git).map(|head| Prepared::UpToDate { head });
    }
    git.prepare_merge("HEAD", &from_rev, scratch, message)
        .map(|p| match p {
            Prepared::Conflict { files, detail } => Prepared::Conflict {
                files: files.clone(),
                detail: format!(
                    "landing {from_rev} on main conflicts in {}: {detail}",
                    files.join(", ")
                ),
            },
            other => other,
        })
        .map_err(|e| format!("landing {from_rev} could not run: {e}"))
}

/// Lands a squash made ready on `base`: moves main to `commit` by a fast-forward, so what lands
/// is what was made and checked.
pub(crate) fn land(git: &Git, merge: &CommitId, base: &CommitId) -> Result<Landed, String> {
    git.land(git.project_dir(), merge, base)
        .map_err(|e| format!("the landing could not be made: {e}"))
}

/// Frees the disk an agent's build took once its work on `task` has merged: the files git ignores
/// in the worktree it worked in, such as `target` or `node_modules`, are moved aside at once and
/// removed on a thread of their own. Its branch holds the work. Returns what was moved. The rule
/// of R12: a worktree holds build output only while its work is open. A task's worktree goes
/// whole once no driver works in it; this frees the disk before then.
pub(crate) fn drop_build_output(
    git: &Git,
    agent: AgentId,
    task: Option<TaskId>,
) -> Result<Vec<String>, String> {
    let worktree = match task.map(|t| git.task_worktree_path(agent, t)) {
        Some(dir) if dir.exists() => dir,
        _ => git.worktree_path(agent),
    };
    if !worktree.exists() {
        return Ok(Vec::new());
    }
    let trash = git.project_dir().join(".x100").join("trash");
    static DROPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = DROPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let into = trash.join(format!("{agent}-{}-{n}", std::process::id()));
    let moved = git
        .move_ignored(&worktree, &into)
        .map_err(|e| format!("could not move {agent}'s build output aside: {e}"))?;
    // What an earlier daemon, killed before it finished, left in the trash goes with it.
    let ours = format!("-{}-", std::process::id());
    std::thread::spawn(move || {
        let _ = std::fs::remove_dir_all(&into);
        for left in std::fs::read_dir(&trash).into_iter().flatten().flatten() {
            if !left.file_name().to_string_lossy().contains(&ours) {
                let _ = std::fs::remove_dir_all(left.path());
            }
        }
    });
    Ok(moved)
}

/// Moves what each lead and worker held on its own branch, under a build that kept one branch per
/// agent for all its tasks, onto a branch per task. Each open task the agent holds, or held and
/// handed on, and has no branch for starts one from its own branch, with what its worktree had
/// uncommitted committed to it first, so nothing is lost; its first merge may then carry the work
/// of its other tasks as well. A task handed on needs one as much as one held: the accept of the
/// work below comes back to it.
/// Its own worktree goes once everything in it is on those branches. Runs as the daemon starts,
/// and finds nothing to do once each agent's tasks have their branches. Blocks.
pub(crate) fn adopt(git: &Git, state: &ProjectState, clock: &dyn Clock) -> Vec<ProjectEvent> {
    let mut events = Vec::new();
    for a in state.agents() {
        if hands_out(state, a.id) || !git.worktree_path(a.id).exists() {
            continue;
        }
        let held: Vec<TaskId> = state
            .tasks()
            .filter(|t| {
                matches!(
                    t.state,
                    TaskState::Pending(_) | TaskState::InProgress(_) | TaskState::InReview(..)
                ) && t
                    .state
                    .assignment()
                    .is_some_and(|x| x.chain().any(|h| h.assignee == a.id))
            })
            .map(|t| t.task.id)
            .filter(|t| {
                !state.task_branches(*t).any(|b| b.worker == a.id)
                    && git.resolve(&task_branch(a.id, *t)).is_err()
            })
            .collect();
        if held.is_empty() {
            continue;
        }
        // Work the commit would refuse, as undoing merged work, stays in the worktree, which
        // stays with it; the branches start from what is committed.
        let committed = commit(git, a.id);
        if let Err(e) = &committed {
            eprintln!(
                "x100: {}'s worktree stays where it is, uncommitted: {e}",
                a.id
            );
        }
        let mut all = true;
        for t in held {
            match new_task_branch(git, a.id, t, &branch(a.id), clock) {
                Ok(e) => events.push(e),
                Err(e) => {
                    all = false;
                    eprintln!("x100: {}'s work on {t} has no branch of its own: {e}", a.id);
                }
            }
        }
        if committed.is_ok()
            && all
            && let Err(e) = git.remove_worktree(a.id)
        {
            eprintln!("x100: could not remove {}'s own worktree: {e}", a.id);
        }
    }
    events
}

/// Removes the agent's worktree for a task, with its build output; the branch stays. Blocks.
pub(crate) fn remove_task_worktree(git: &Git, agent: AgentId, task: TaskId) -> Result<(), String> {
    if !git.task_worktree_path(agent, task).exists() {
        return Ok(());
    }
    git.remove_task_worktree(agent, task)
        .map_err(|e| format!("could not remove {agent}'s worktree for {task}: {e}"))
}

/// What main points at now: the project's checkout.
pub(crate) fn main_head(git: &Git) -> Result<CommitId, String> {
    git.resolve("HEAD")
        .map_err(|e| format!("could not read main: {e}"))
}

/// What getting an agent's worktree ready for a turn did.
#[derive(Debug, Default)]
pub(crate) struct Ready {
    /// `BranchCreated` for a new task branch, `BranchRefreshed` when the branch took main in, and
    /// what was committed first.
    pub events: Vec<ProjectEvent>,
    /// What the turn must be told: a refresh that conflicted.
    pub notes: Vec<String>,
}

/// Makes sure the agent has its own worktree, from main, and brings main into it. The chief's is
/// never committed, so a change of its own stays there and may hold main back, which it is told.
/// A project with no code directory yet has only `scratch`, which is made if it is missing.
pub(crate) fn ready(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    hands_out: bool,
) -> Result<Ready, String> {
    let Some(git) = git else {
        return std::fs::create_dir_all(scratch)
            .map(|()| Ready::default())
            .map_err(|e| format!("could not make the scratch directory: {e}"));
    };
    let path = git.worktree_path(agent);
    let mut ready = Ready::default();
    let name = branch(agent);
    if !path.exists() {
        let main = main_branch(git)?;
        git.create_worktree(agent, &name, &main)
            .map_err(|e| format!("could not create the worktree: {e}"))?;
        tell_socket_room(&path);
        return Ok(ready);
    }
    if let Some(note) = git
        .unresolved_head(&path, &name)
        .map_err(|e| e.to_string())?
    {
        ready.notes.push(note);
        return Ok(ready);
    }
    if !hands_out {
        commit(git, agent)?;
    }
    take_main(git, &path, &name, agent, &mut ready)?;
    Ok(ready)
}

/// The merge request of `agent`'s work on `task` as its branch has it now: what it changes on
/// the commit it shares with main. `None` when the agent has no branch for the task, as the
/// chief, whose work lands through its leads'.
pub(crate) fn change_of(
    git: &Git,
    agent: AgentId,
    task: TaskId,
) -> Result<Option<x100_core::review::ChangeSummary>, String> {
    let branch = task_branch(agent, task);
    let Ok(commit) = git.resolve(&branch) else {
        return Ok(None);
    };
    let main = main_branch(git)?;
    let base = git
        .merge_base(&main, &commit.0)
        .map_err(|e| format!("could not find where {branch} leaves {main}: {e}"))?;
    let changed = git
        .changed(&base, &commit)
        .map_err(|e| format!("could not read what {branch} changes: {e}"))?;
    Ok(Some(x100_core::review::ChangeSummary::of(
        branch, base, commit, &changed,
    )))
}

/// The name of the branch the project's checkout has: main, where every task lands.
pub(crate) fn main_branch(git: &Git) -> Result<String, String> {
    git.current_branch(git.project_dir())
        .map_err(|e| format!("could not read the project's branch: {e}"))
}

fn head_of(git: &Git, rev: &str) -> Result<CommitId, String> {
    git.resolve(rev)
        .map_err(|e| format!("could not read {rev}: {e}"))
}

/// Whether the agent's worktree holds work the project's checkout does not have yet: committed to
/// its branch or still only in its files. Only reads.
pub(crate) fn unmerged(git: &Git, agent: AgentId) -> Result<bool, String> {
    let dir = git.worktree_path(agent);
    if !dir.exists() {
        return Ok(false);
    }
    // From where the two last met, so work that reached the checkout another way since does not
    // count as the agent's.
    let base = git
        .merge_base("HEAD", &branch(agent))
        .map_err(|e| format!("could not compare {agent}'s branch with the project's: {e}"))?;
    git.diff_since(&dir, &base)
        .map(|d| !d.files.is_empty())
        .map_err(|e| format!("could not read {agent}'s worktree: {e}"))
}

/// The pages, in the sense of [`x100_core::evidence::is_page`], that the agent's work on `task`
/// adds or changes against main: committed or still only in its files. Only reads.
pub(crate) fn pages(
    git: &Git,
    agent: AgentId,
    task: Option<TaskId>,
) -> Result<Vec<String>, String> {
    let (dir, rev) = match task {
        Some(t) if git.task_worktree_path(agent, t).exists() => {
            (git.task_worktree_path(agent, t), task_branch(agent, t))
        }
        _ => (git.worktree_path(agent), branch(agent)),
    };
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let main = main_branch(git)?;
    let base = git
        .merge_base(&main, &rev)
        .map_err(|e| format!("could not compare {agent}'s branch with {main}: {e}"))?;
    let diff = git
        .diff_since(&dir, &base)
        .map_err(|e| format!("could not read {agent}'s worktree: {e}"))?;
    Ok(diff
        .files
        .into_iter()
        .filter(|c| c.kind != ChangeKind::Deleted && x100_core::evidence::is_page(&c.path))
        .map(|c| c.path)
        .collect())
}

/// Whether `items` deliver `task` to `agent` again, its turn to work on it: a delegation, a
/// send-back, a landing that failed or a reopening, after which its branch takes main in.
pub(crate) fn delivered(
    state: &ProjectState,
    agent: AgentId,
    task: TaskId,
    items: &[InboxItemId],
) -> bool {
    let Some(a) = state.agent(agent) else {
        return false;
    };
    items.iter().any(|item| {
        matches!(a.items.get(item), Some(InboxItem::Task { task: t }) if *t == task)
            && state.task(task).is_some_and(|t| match &t.state {
                TaskState::Pending(asg) => asg.assignee == agent,
                s => s.worked_by() == Some(agent),
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@x100"])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A project whose main branch has one commit, and a branch `side` with one more.
    fn project() -> (tempfile::TempDir, Git) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        sh(p, &["init", "-q", "-b", "main"]);
        std::fs::write(p.join("a.txt"), "a\n").unwrap();
        sh(p, &["add", "a.txt"]);
        sh(p, &["commit", "-qm", "a"]);
        sh(p, &["checkout", "-q", "-b", "side"]);
        std::fs::write(p.join("b.txt"), "b\n").unwrap();
        sh(p, &["add", "b.txt"]);
        sh(p, &["commit", "-qm", "b"]);
        sh(p, &["checkout", "-q", "main"]);
        let git = Git::new(p.to_path_buf());
        (dir, git)
    }

    #[test]
    fn a_task_branch_starts_from_main_takes_main_in_when_delivered_and_lands_as_one_commit() {
        let (dir, git) = project();
        let clock = x100_core::time::FakeClock::default();
        let (a, t) = (AgentId::from_u128(1), TaskId::from_u128(2));
        let made = ready_task(Some(&git), dir.path(), a, t, None, None, &clock).unwrap();
        assert!(
            matches!(made.events.as_slice(), [ProjectEvent::BranchCreated(b)] if b.base == git.resolve("main").unwrap()),
            "the branch starts from main: {:?}",
            made.events
        );
        let work = git.task_worktree_path(a, t);
        std::fs::write(work.join("w.txt"), "work\n").unwrap();
        // Main moves on while the task is out, as another task lands.
        sh(dir.path(), &["merge", "-q", "--no-edit", "side"]);
        let again = ready_task(Some(&git), dir.path(), a, t, Some(None), None, &clock).unwrap();
        assert!(again.notes.is_empty(), "{:?}", again.notes);
        assert!(
            again.events.iter().any(|e| matches!(
                e,
                ProjectEvent::BranchRefreshed {
                    from: Party::Builder,
                    ..
                }
            )),
            "{:?}",
            again.events
        );
        assert!(work.join("b.txt").exists(), "main's work is in the branch");
        assert!(work.join("w.txt").exists(), "the task's own work stays");

        let scratch = dir.path().join("scratch");
        let message = "T-002: the work\n\nCloses T-002";
        let Prepared::Ready { commit, base } = prepare(&git, a, t, message, &scratch).unwrap()
        else {
            panic!("the landing is made ready")
        };
        assert!(matches!(land(&git, &commit, &base), Ok(Landed::Landed)));
        let main = git.resolve("main").unwrap();
        assert_eq!(main, commit);
        assert_eq!(
            git.first_parent(&main).unwrap(),
            Some(base),
            "one commit on main"
        );
        assert!(!git.is_merge(&main).unwrap(), "a squash, not a merge");
        let log = std::process::Command::new("git")
            .args([
                "-C",
                &dir.path().display().to_string(),
                "log",
                "-1",
                "--format=%B",
            ])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), message);
        // Landed, the branch has nothing more for main.
        assert!(matches!(
            prepare(&git, a, t, message, &scratch),
            Ok(Prepared::UpToDate { .. })
        ));
    }

    #[test]
    fn a_task_with_no_branch_has_nothing_to_land() {
        let (dir, git) = project();
        let (a, t) = (AgentId::from_u128(1), TaskId::from_u128(2));
        let made = prepare(&git, a, t, "T-002: x", &dir.path().join("scratch")).unwrap();
        assert_eq!(
            made,
            Prepared::UpToDate {
                head: git.resolve("main").unwrap()
            }
        );
    }
}
