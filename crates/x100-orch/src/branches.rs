//! Agents' branches. Each agent works in its own worktree on the branch `x100/<agent>`, which
//! starts from its delegator's branch, or from the project's main branch for the CEO. Work moves up
//! the tree by merging: an accepted task merges the assignee's branch into the delegator's, and the
//! CEO's report on the builder's task merges the CEO's branch into main. Work moves down when a task
//! reaches an agent: its delegator's branch is merged into the agent's first.
//!
//! The chief hands all of its work out, so its branch takes work only by the daemon's merges. It
//! has a settled ref, `refs/x100/settled/<agent>`, where the daemon last left its branch, which
//! its sandbox cannot write. Its worktree is never committed, others take its work from the
//! settled ref and never from the branch, and whatever the worktree has that the settled ref does
//! not is the agent's own change, which stops its report or accept until it is undone. Non-chief
//! leads and workers may edit files directly and carry no settled ref.
//!
//! A lead or a worker works on each task in a worktree of its own, `.x100/worktrees/<agent>-<task>/`,
//! on the branch `x100/<agent>-<task>` ([`task_branch`]), which starts from the branch its
//! delegator holds the task's work on: its delegator's branch for the task, or for the task above
//! it, or its delegator's own branch. Its accept merges that branch back there, so each task's
//! merge carries that task's work and no other's. Its worktree goes once the task is done and no
//! driver works in it; the branch stays. The agent's own worktree is for what reaches it on no
//! task while it holds none.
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

/// The branch of a lead's or a worker's work on one task. Named for the agent as well as the task,
/// so a task handed on between two agents has a branch for each: each agent's work stays its own,
/// and comes up only through a merge.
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

fn settled_ref(agent: AgentId) -> String {
    format!("refs/x100/settled/{agent}")
}

/// Where the daemon last left the branch of an agent that hands its work out. Only such agents
/// have one.
fn settled(git: &Git, agent: AgentId) -> Option<CommitId> {
    git.resolve(&settled_ref(agent)).ok()
}

fn settle(git: &Git, agent: AgentId) -> Result<(), String> {
    let head = head_of(git, &branch(agent))?;
    git.set_ref(&settled_ref(agent), &head)
        .map_err(|e| format!("could not record where {agent}'s branch is: {e}"))
}

/// Deletes any leftover settled ref for an agent that is no longer held to delegation-only mode
/// (such as a lead created under an earlier build before leads could edit code directly).
pub(crate) fn clear_stale_settled(git: &Git, agent: AgentId) -> Result<(), String> {
    if settled(git, agent).is_some() {
        git.delete_ref(&settled_ref(agent))
            .map_err(|e| format!("could not clear stale settled ref for {agent}: {e}"))?;
    }
    Ok(())
}

/// Whether the agent hands all of its work out to agents below it: only the chief is held
/// strictly to delegation-only mode; other managers are encouraged to delegate in prompts but
/// may edit code directly when needed.
pub(crate) fn hands_out(state: &ProjectState, agent: AgentId) -> bool {
    state
        .project()
        .and_then(|p| p.team.position(agent))
        .is_some_and(|p| matches!(p, Position::Ceo { .. }))
}

/// The files an agent that hands its work out changed itself: what its worktree, committed or
/// not, has that its settled ref does not. Empty for a worker. Only reads.
pub(crate) fn own_changes(git: &Git, agent: AgentId) -> Result<Vec<String>, String> {
    let Some(base) = settled(git, agent) else {
        return Ok(Vec::new());
    };
    git.diff_since(&git.worktree_path(agent), &base)
        .map(|d| d.files.into_iter().map(|c| c.path).collect())
        .map_err(|e| format!("could not read {agent}'s worktree: {e}"))
}

/// Why an agent that hands its work out may not go on while it has changes of its own, and how
/// to undo them.
pub(crate) fn own_changes_words(agent: AgentId, files: &[String]) -> String {
    const SHOWN: usize = 10;
    let mut named = files
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > SHOWN {
        named.push_str(&format!(" and {} more", files.len() - SHOWN));
    }
    format!(
        "you changed these files yourself: {named}. The chief does not change the project's \
         files: workers do, and only their work is merged. Give this work to a worker with \
         `delegate`. Then put your working directory back as x100 left it, with \
         `git reset --hard {} && git clean -fd`, and try again. A file that running the project \
         makes, such as data or build output, belongs in .gitignore: have a worker add it.",
        settled_ref(agent)
    )
}

/// Where accepted work is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// The delegator's worktree.
    Agent(AgentId),
    /// The delegator's branch for the task, when it handed on a task it ran on a branch of its own:
    /// the work comes back to the task it was handed on from, and to no other of the delegator's.
    Task(AgentId, TaskId),
    /// The project's own checkout, for the builder's tasks.
    Main,
}

impl Target {
    /// Where `delegator`'s accept of `task` merges: its branch for the task, if it handed the task
    /// on, or for the task above it that it holds, as [`branch_task`] finds; otherwise its own
    /// branch, as the chief's is.
    pub(crate) fn accepting(state: &ProjectState, delegator: AgentId, task: TaskId) -> Target {
        match branch_task(state, delegator, task) {
            Some(t) => Target::Task(delegator, t),
            None => Target::Agent(delegator),
        }
    }
}

/// The task whose branch of `agent`'s holds `task`'s work: `task` itself, when the agent has a
/// branch for it, or else the nearest task above it that the agent has one for. A delegated task
/// is part of a task its delegator holds, so its work goes down from and comes back to that
/// task's branch, and to no other of the delegator's.
pub(crate) fn branch_task(state: &ProjectState, agent: AgentId, task: TaskId) -> Option<TaskId> {
    state.ancestry(task).into_iter().find(|t| {
        state
            .task_branches(*t)
            .any(|b| b.worker == agent && b.status != BranchStatus::Discarded)
    })
}

/// Commits everything in the agent's worktree to its branch, if it has a worktree and anything to
/// commit. Called when the agent is between turns or blocked on the tool call that needs it, so
/// nothing writes to the worktree meanwhile. An agent that hands its work out has nothing of its
/// own to commit.
pub(crate) fn commit(git: &Git, agent: AgentId) -> Result<(), String> {
    let dir = git.worktree_path(agent);
    if !dir.exists() || settled(git, agent).is_some() {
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
/// from `from`'s branch for `from_task`, as [`branch_task`] found it, so the work begun before a
/// hand-on, or the work of the task it is part of, moves down with it; otherwise from `from`'s
/// branch. A worktree removed while its branch stays is made again on that branch.
pub(crate) fn ready_task(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    task: TaskId,
    from: Party,
    from_task: Option<TaskId>,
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
        }
        return Ok(ready);
    }
    if git.resolve(&name).is_ok() {
        git.create_task_worktree(agent, task, &name, &name)
            .map_err(|e| format!("could not make the task worktree again: {e}"))?;
    } else {
        let base_ref = match (from, from_task) {
            (Party::Agent(d), Some(t)) if git.resolve(&task_branch(d, t)).is_ok() => {
                task_branch(d, t)
            }
            _ => branch_of(git, from)?,
        };
        ready
            .events
            .push(new_task_branch(git, agent, task, &base_ref, clock)?);
    }
    tell_socket_room(&path);
    Ok(ready)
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

/// The task a lead's accept of `task` should merge into a branch for, when the lead has a branch
/// for neither `task` nor any task above it, as a lead may that handed a task on, or delegated a
/// part of one, under a build that kept one branch per agent ([`adopt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unbranched {
    /// The nearest of `task` and the tasks above it that the lead held, handed on since or not.
    pub held: TaskId,
    /// Who gave the lead `held`, and that party's branch for it, for a lead with no branch of
    /// its own to start one from.
    pub from: Party,
    pub from_task: Option<TaskId>,
}

impl Unbranched {
    /// `None` when `lead` has a branch for `task` or a task above it, or held none of them.
    pub(crate) fn of(state: &ProjectState, lead: AgentId, task: TaskId) -> Option<Unbranched> {
        if branch_task(state, lead, task).is_some() {
            return None;
        }
        state.ancestry(task).into_iter().find_map(|held| {
            let had = state
                .task(held)?
                .state
                .assignment()?
                .chain()
                .find(|a| a.assignee == lead)?;
            let from_task = match had.delegator {
                Party::Agent(d) => branch_task(state, d, held),
                Party::Builder => None,
            };
            Some(Unbranched {
                held,
                from: had.delegator,
                from_task,
            })
        })
    }
}

/// Makes `lead`'s branch for the task it held that an accept's work comes back to, and says
/// `BranchCreated`, so the accept merges there and not into its own branch, which may have no
/// worktree. The branch starts from the lead's own branch where it has one, as [`adopt`] starts
/// one, so nothing on it is lost; otherwise where [`ready_task`] starts one. A branch git has and
/// the log does not, from a start cut short, is recorded as it is. Blocks.
pub(crate) fn ready_unbranched(
    git: &Git,
    lead: AgentId,
    u: Unbranched,
    clock: &dyn Clock,
) -> Result<ProjectEvent, String> {
    let (from, from_task) = if git.resolve(&branch(lead)).is_ok() {
        (Party::Agent(lead), None)
    } else {
        (u.from, u.from_task)
    };
    let ready = ready_task(
        Some(git),
        git.project_dir(),
        lead,
        u.held,
        from,
        from_task,
        clock,
    )?;
    match ready.events.into_iter().next() {
        Some(made) => Ok(made),
        None => {
            let head = head_of(git, &task_branch(lead, u.held))?;
            Ok(branch_created(lead, u.held, head, clock))
        }
    }
}

/// What a merge goes into, as git names it: an agent's work as [`work_of`] says, or the
/// project's checkout, on whatever branch the builder has it.
fn target_rev(git: &Git, into: Target) -> String {
    match into {
        Target::Agent(a) => work_of(git, a),
        Target::Task(a, t) => task_branch(a, t),
        Target::Main => "HEAD".to_owned(),
    }
}

/// What `agent`'s work on `task` merges into once accepted, as git names it, for the agent to
/// compare its own work against: its delegator's branch, as [`crate::tools::MergePlan`] works it
/// out for the latest holder. `None` for a task the builder gave, which merges into the
/// project's checkout, and for a task `agent` never held.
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
        Party::Agent(delegator) => Some(target_rev(git, Target::accepting(state, delegator, task))),
        Party::Builder => None,
    }
}

/// Makes `from`'s merge into `into` ready in a worktree of its own under `scratch`, so nothing
/// moves until it lands. When `from` has a branch of its own for `task` ([`task_branch`]), merges
/// that branch instead of `from`'s agent branch, so the merge carries that task's work and no
/// other's. A conflict is a result, stated as git found it.
pub(crate) fn prepare(
    git: &Git,
    from: AgentId,
    task: Option<TaskId>,
    into: Target,
    scratch: &Path,
) -> Result<Prepared, String> {
    let from_rev = match task {
        Some(t) if git.resolve(&task_branch(from, t)).is_ok() => task_branch(from, t),
        _ => work_of(git, from),
    };
    git.prepare_merge(&target_rev(git, into), &from_rev, scratch)
        .map(|p| match p {
            Prepared::Conflict { files, detail } => Prepared::Conflict {
                files: files.clone(),
                detail: format!(
                    "merging {from_rev} conflicts in {}: {detail}",
                    files.join(", ")
                ),
            },
            other => other,
        })
        .map_err(|e| format!("merging {from_rev} could not run: {e}"))
}

/// Lands a merge made ready on `base`: moves `into` to `commit` by a fast-forward, so what lands
/// is what was made and checked. An agent's own changes stop it, as they stop its accept.
pub(crate) fn land(
    git: &Git,
    into: Target,
    merge: &CommitId,
    base: &CommitId,
) -> Result<Landed, String> {
    let dir = match into {
        Target::Agent(a) => {
            // The accept was refused for these when it was planned; this catches changes made
            // while the merge waited, which would otherwise settle with it.
            let own = own_changes(git, a)?;
            if !own.is_empty() {
                return Err(format!(
                    "the delegator {a} cannot take it yet: {}",
                    own_changes_words(a, &own)
                ));
            }
            // A worktree that would undo merged work is left as it is, and the merge lands on
            // the branch as committed: the delegator's next commit is refused, naming it.
            let dir = git.worktree_path(a);
            if !dir.exists() {
                let name = branch(a);
                git.create_worktree(a, &name, &name)
                    .map_err(|e| format!("could not make {a}'s worktree again: {e}"))?;
            }
            if undoing(git, &dir)?.is_empty() {
                commit(git, a)?;
            }
            dir
        }
        // What the agent left in its worktree for the task is committed to its branch first, as
        // for its own branch, unless that would undo merged work.
        Target::Task(a, t) => {
            let dir = git.task_worktree_path(a, t);
            if !dir.exists() {
                let name = task_branch(a, t);
                git.create_task_worktree(a, t, &name, &name)
                    .map_err(|e| format!("could not make {a}'s worktree for {t} again: {e}"))?;
            }
            if undoing(git, &dir)?.is_empty() {
                git.commit(&dir, &format!("x100: work of {a} on {t}"))
                    .map_err(|e| format!("could not commit {a}'s work on {t}: {e}"))?;
            }
            dir
        }
        Target::Main => git.project_dir().to_path_buf(),
    };
    let landed = git
        .land(&dir, merge, base)
        .map_err(|e| format!("the merge could not land: {e}"))?;
    if let (Landed::Landed | Landed::Already, Target::Agent(a)) = (&landed, into)
        && settled(git, a).is_some()
    {
        settle(git, a)?;
    }
    Ok(landed)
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
                    TaskState::InProgress(_) | TaskState::InReview(..) | TaskState::Promoting(..)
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

/// What `into` points at now: its work as others take it, or the project's checkout.
pub(crate) fn target_head(git: &Git, into: Target) -> Result<CommitId, String> {
    let rev = target_rev(git, into);
    git.resolve(&rev)
        .map_err(|e| format!("could not read {rev}: {e}"))
}

/// Where others take an agent's work from: the settled ref of one that hands its work out, so
/// nothing it changed itself goes with it, and the branch of any other.
fn work_of(git: &Git, agent: AgentId) -> String {
    match settled(git, agent) {
        Some(_) => settled_ref(agent),
        None => branch(agent),
    }
}

/// What getting an agent's worktree ready for a turn did.
#[derive(Debug, Default)]
pub(crate) struct Ready {
    /// `BranchRefreshed` for each delegator whose work the agent's branch now holds.
    pub events: Vec<ProjectEvent>,
    /// What the turn must be told: a refresh that conflicted.
    pub notes: Vec<String>,
}

/// Makes sure the agent has a worktree, and brings its branch up to date with each party that
/// delegated it a task in this turn. A new worktree starts from the first of them, or from `home`:
/// the agent's parent, or the builder for the CEO. A project with no code directory yet has only
/// `scratch`, which is made if it is missing. An agent that `hands_out` its work gets its settled
/// ref here, and its branch is not refreshed while it has changes of its own.
pub(crate) fn ready(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    hands_out: bool,
    home: Party,
    delegators: &[Party],
) -> Result<Ready, String> {
    let Some(git) = git else {
        return std::fs::create_dir_all(scratch)
            .map(|()| Ready::default())
            .map_err(|e| format!("could not make the scratch directory: {e}"));
    };
    let path = git.worktree_path(agent);
    let mut ready = Ready::default();
    if path.exists()
        && let Some(note) = git
            .unresolved_head(&path, &branch(agent))
            .map_err(|e| e.to_string())?
    {
        ready.notes.push(note);
        return Ok(ready);
    }
    let mut refresh: Vec<Party> = delegators.to_vec();
    if !path.exists() {
        let from = refresh.first().copied().unwrap_or(home);
        let base = branch_of(git, from)?;
        git.create_worktree(agent, &branch(agent), &base)
            .map_err(|e| format!("could not create the worktree: {e}"))?;
        tell_socket_room(&path);
        if !refresh.is_empty() {
            ready.events.push(refreshed(git, agent, from)?);
            refresh.remove(0);
        }
    }
    // Keep settled-ref presence aligned with `hands_out`: create it for delegation-only agents and
    // clear any legacy settled ref left on an agent that is now allowed to edit code directly.
    if hands_out {
        if settled(git, agent).is_none() {
            settle(git, agent)?;
        }
    } else {
        clear_stale_settled(git, agent)?;
    }
    for from in refresh {
        let base = branch_of(git, from)?;
        let own = own_changes(git, agent)?;
        if !own.is_empty() {
            ready.notes.push(format!(
                "Your branch did not take the latest work from {base}, because {}",
                own_changes_words(agent, &own)
            ));
            continue;
        }
        commit(git, agent)?;
        match git.merge(&path, &base) {
            Ok(MergeOutcome::Conflict { files, .. }) => ready.notes.push(format!(
                "Your branch could not take the latest work from {base}: it conflicts in {}. \
                 Work from what you have.",
                files.join(", ")
            )),
            Ok(_) => {
                if hands_out || settled(git, agent).is_some() {
                    settle(git, agent)?;
                }
                ready.events.push(refreshed(git, agent, from)?);
            }
            Err(e) => ready.notes.push(format!(
                "Your branch could not take {base}'s latest work: {e}"
            )),
        }
    }
    Ok(ready)
}

fn refreshed(git: &Git, agent: AgentId, from: Party) -> Result<ProjectEvent, String> {
    Ok(ProjectEvent::BranchRefreshed {
        agent,
        from,
        commit: head_of(git, &branch(agent))?,
    })
}

/// Where a party's work is: an agent's, as [`work_of`] says, or for the builder, the project's
/// main branch (whatever the project's checkout has). An agent that never had a worktree has no
/// work of its own, so its delegatee starts from main.
fn branch_of(git: &Git, party: Party) -> Result<String, String> {
    let main = || {
        git.current_branch(git.project_dir())
            .map_err(|e| format!("could not read the project's branch: {e}"))
    };
    match party {
        Party::Builder => main(),
        Party::Agent(a) if git.resolve(&branch(a)).is_ok() => Ok(work_of(git, a)),
        Party::Agent(_) => main(),
    }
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

/// The pages, in the sense of [`x100_core::evidence::is_page`], that the agent's work adds or
/// changes against `delegator`'s branch, its branch for `delegator_task` if it has one:
/// committed or still only in its files. Only reads. For a chief the worktree is its settled
/// work, since a report is refused while it differs.
pub(crate) fn pages(
    git: &Git,
    agent: AgentId,
    task: Option<TaskId>,
    delegator: Party,
    delegator_task: Option<TaskId>,
) -> Result<Vec<String>, String> {
    let (dir, rev) = match task {
        Some(t) if git.task_worktree_path(agent, t).exists() => {
            (git.task_worktree_path(agent, t), task_branch(agent, t))
        }
        _ => (git.worktree_path(agent), work_of(git, agent)),
    };
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let theirs = match (delegator, delegator_task) {
        (Party::Agent(d), Some(t)) => task_branch(d, t),
        _ => branch_of(git, delegator)?,
    };
    let base = git
        .merge_base(&theirs, &rev)
        .map_err(|e| format!("could not compare {agent}'s branch with {theirs}: {e}"))?;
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

/// Who delegated the tasks among `items` that are in progress with `agent`.
pub(crate) fn delegators(
    state: &ProjectState,
    agent: AgentId,
    items: &[InboxItemId],
) -> Vec<Party> {
    let Some(a) = state.agent(agent) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        if let Some(InboxItem::Task { task }) = a.items.get(item)
            && let Some(TaskState::InProgress(asg)) = state.task(*task).map(|t| &t.state)
            && asg.assignee == agent
            && !out.contains(&asg.delegator)
        {
            out.push(asg.delegator);
        }
    }
    out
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

    /// Makes `side`'s merge into `into` ready and lands it, as an accept does.
    fn merge_side(git: &Git, into: Target, scratch: &Path) -> Result<Landed, String> {
        let Prepared::Ready { commit, .. } = git
            .prepare_merge(&target_rev(git, into), "side", scratch)
            .unwrap()
        else {
            panic!("the merge is made ready")
        };
        let base = git.first_parent(&commit).unwrap().unwrap();
        land(git, into, &commit, &base)
    }

    #[test]
    fn a_merge_lands_on_a_branch_whose_worktree_is_gone_by_making_it_again() {
        let (dir, git) = project();
        let (a, t) = (AgentId::from_u128(1), TaskId::from_u128(2));
        // The agent's own branch and its branch for a task, as an earlier start left them: there,
        // with no worktree.
        sh(dir.path(), &["branch", &branch(a), "main"]);
        sh(dir.path(), &["branch", &task_branch(a, t), "main"]);
        for (n, into) in [Target::Agent(a), Target::Task(a, t)]
            .into_iter()
            .enumerate()
        {
            let worktree = match into {
                Target::Task(..) => git.task_worktree_path(a, t),
                _ => git.worktree_path(a),
            };
            assert!(!worktree.exists());
            let scratch = dir.path().join(format!("scratch-{n}"));
            let landed = merge_side(&git, into, &scratch);
            assert!(matches!(landed, Ok(Landed::Landed)), "{into:?}: {landed:?}");
            assert!(
                worktree.join("b.txt").exists(),
                "{into:?}'s worktree is made again, with the merge"
            );
            assert_ne!(
                git.resolve(&target_rev(&git, into)).unwrap(),
                git.resolve("main").unwrap(),
                "{into:?}'s branch moved"
            );
        }
    }
}
