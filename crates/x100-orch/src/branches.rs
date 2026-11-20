//! Agents' branches. Each agent works in its own worktree on the branch `x100/<agent>`, which
//! starts from its delegator's branch, or from the project's main branch for the CEO. Work moves up
//! the tree by merging: an accepted task merges the assignee's branch into the delegator's, and the
//! CEO's report on the builder's task merges the CEO's branch into main. Work moves down when a task
//! reaches an agent: its delegator's branch is merged into the agent's first.
//!
//! The chief and the leads hand all of their work out, so their branches take work only by the
//! daemon's merges. Each has a settled ref, `refs/x100/settled/<agent>`, where the daemon last left
//! its branch, which its sandbox cannot write. Their worktrees are never committed, others take
//! their work from the settled ref and never from the branch, and whatever the worktree has that
//! the settled ref does not is the agent's own change, which stops its report or accept until it
//! is undone. So nothing a chief or a lead writes itself reaches the project, whatever its harness
//! lets it run.
//!
//! These block on git, so they run on a blocking thread.

use std::path::Path;

use x100_core::agent::Position;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, InboxItemId};
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::TaskState;
use x100_store::Git;
use x100_store::git::{ChangeKind, Landed, MergeOutcome, Prepared};

pub(crate) fn branch(agent: AgentId) -> String {
    format!("x100/{agent}")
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

/// Whether the agent hands all of its work out to agents below it: the chief and the leads do.
pub(crate) fn hands_out(state: &ProjectState, agent: AgentId) -> bool {
    state
        .project()
        .and_then(|p| p.team.position(agent))
        .is_some_and(|p| !matches!(p, Position::Worker { .. }))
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
        "you changed these files yourself: {named}. The chief and the leads do not change the \
         project's files: workers do, and only their work is merged. Give this work to a worker \
         with `delegate`. Then put your working directory back as x100 left it, with \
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
    /// The project's own checkout, for the builder's tasks.
    Main,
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
    git.commit(&dir, &format!("x100: work of {agent}"))
        .map(drop)
        .map_err(|e| format!("could not commit {agent}'s work: {e}"))
}

/// What a merge goes into, as git names it: an agent's work as [`work_of`] says, or the
/// project's checkout, on whatever branch the builder has it.
fn target_rev(git: &Git, into: Target) -> String {
    match into {
        Target::Agent(a) => work_of(git, a),
        Target::Main => "HEAD".to_owned(),
    }
}

/// Makes `from`'s merge into `into` ready in a worktree of its own under `scratch`, so nothing
/// moves until it lands. A conflict is a result, stated as git found it.
pub(crate) fn prepare(
    git: &Git,
    from: AgentId,
    into: Target,
    scratch: &Path,
) -> Result<Prepared, String> {
    let from_rev = work_of(git, from);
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
            commit(git, a)?;
            git.worktree_path(a)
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

/// Frees the disk an agent's build took once its work has merged: the files git ignores in its
/// worktree, such as `target` or `node_modules`, are moved aside at once and removed on a thread
/// of their own. Its branch holds the work, and its next task builds again. Returns what was
/// moved. The rule of R12: a worktree holds build output only while its agent has work open.
pub(crate) fn drop_build_output(git: &Git, agent: AgentId) -> Result<Vec<String>, String> {
    let worktree = git.worktree_path(agent);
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
    let mut refresh: Vec<Party> = delegators.to_vec();
    if !path.exists() {
        let from = refresh.first().copied().unwrap_or(home);
        let base = branch_of(git, from)?;
        git.create_worktree(agent, &branch(agent), &base)
            .map_err(|e| format!("could not create the worktree: {e}"))?;
        if !refresh.is_empty() {
            ready.events.push(refreshed(git, agent, from)?);
            refresh.remove(0);
        }
    }
    // A promoted worker's own work, on its branch, is settled with it.
    if hands_out && settled(git, agent).is_none() {
        settle(git, agent)?;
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
                if hands_out {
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
/// changes against `delegator`'s branch: committed or still only in its files. Only reads. For a
/// chief or a lead the worktree is its settled work, since a report is refused while it differs.
pub(crate) fn pages(git: &Git, agent: AgentId, delegator: Party) -> Result<Vec<String>, String> {
    let dir = git.worktree_path(agent);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let theirs = branch_of(git, delegator)?;
    let base = git
        .merge_base(&theirs, &work_of(git, agent))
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

/// What the agent's worktree has changed since `base`, for its start pack.
pub(crate) fn diff_since(git: &Git, agent: AgentId, base: &CommitId) -> Option<String> {
    let dir = git.worktree_path(agent);
    let diff = git.diff_since(&dir, base).ok()?;
    if diff.files.is_empty() {
        return None;
    }
    let mut text: String = diff
        .files
        .iter()
        .map(|c| format!("{:?} {}\n", c.kind, c.path))
        .collect();
    text.push('\n');
    text.push_str(&diff.patch);
    Some(text)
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
