use std::path::{Path, PathBuf};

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

pub(crate) fn task_branch(agent: AgentId, task: TaskId) -> String {
    format!("x100/{agent}-{task}")
}

pub(crate) fn worktree_dir(git: &Git, agent: AgentId, task: Option<TaskId>) -> PathBuf {
    match task {
        Some(t) => git.task_worktree_path(agent, t),
        None => git.worktree_path(agent),
    }
}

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

fn undoing(git: &Git, dir: &Path) -> Result<Vec<x100_store::git::Undone>, String> {
    git.undone_merges(dir)
        .map_err(|e| format!("could not check the commit: {e}"))
}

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

pub(crate) fn ready_task(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    task: TaskId,
    refresh: Option<Option<BranchId>>,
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
        let base = main_branch(git)?;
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

pub(crate) fn ready_review(
    git: Option<&Git>,
    scratch: &Path,
    agent: AgentId,
    task: TaskId,
    commit: Option<CommitId>,
) -> Result<Ready, String> {
    let Some(git) = git else {
        return std::fs::create_dir_all(scratch)
            .map(|()| Ready::default())
            .map_err(|e| format!("could not make the scratch directory: {e}"));
    };
    let path = git.task_worktree_path(agent, task);
    if path.exists() {
        return Ok(Ready::default());
    }
    let at = match commit {
        Some(c) => c.0,
        None => main_branch(git)?,
    };
    git.create_task_worktree(agent, task, &task_branch(agent, task), &at)
        .map_err(|e| format!("could not check out the reported commit: {e}"))?;
    tell_socket_room(&path);
    Ok(Ready::default())
}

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

fn tell_socket_room(worktree: &Path) {
    if let Some(why) = x100_store::git::socket_room(worktree) {
        eprintln!("x100: {why}");
    }
}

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

pub(crate) fn land(git: &Git, merge: &CommitId, base: &CommitId) -> Result<Landed, String> {
    git.land(git.project_dir(), merge, base)
        .map_err(|e| format!("the landing could not be made: {e}"))
}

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

pub(crate) fn adopt(git: &Git, state: &ProjectState, clock: &dyn Clock) -> Vec<ProjectEvent> {
    let mut events = Vec::new();
    for a in state.agents() {
        if state.is_lead(a.id) || !git.worktree_path(a.id).exists() {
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

pub(crate) fn remove_task_worktree(git: &Git, agent: AgentId, task: TaskId) -> Result<(), String> {
    if !git.task_worktree_path(agent, task).exists() {
        return Ok(());
    }
    git.remove_task_worktree(agent, task)
        .map_err(|e| format!("could not remove {agent}'s worktree for {task}: {e}"))
}

pub(crate) fn main_head(git: &Git) -> Result<CommitId, String> {
    git.resolve("HEAD")
        .map_err(|e| format!("could not read main: {e}"))
}

#[derive(Debug, Default)]
pub(crate) struct Ready {
    pub events: Vec<ProjectEvent>,
    pub notes: Vec<String>,
}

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

pub(crate) fn main_branch(git: &Git) -> Result<String, String> {
    git.current_branch(git.project_dir())
        .map_err(|e| format!("could not read the project's branch: {e}"))
}

fn head_of(git: &Git, rev: &str) -> Result<CommitId, String> {
    git.resolve(rev)
        .map_err(|e| format!("could not read {rev}: {e}"))
}

pub(crate) fn unmerged(git: &Git, agent: AgentId) -> Result<bool, String> {
    let dir = git.worktree_path(agent);
    if !dir.exists() {
        return Ok(false);
    }
    let base = git
        .merge_base("HEAD", &branch(agent))
        .map_err(|e| format!("could not compare {agent}'s branch with the project's: {e}"))?;
    git.diff_since(&dir, &base)
        .map(|d| !d.files.is_empty())
        .map_err(|e| format!("could not read {agent}'s worktree: {e}"))
}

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
        let made = ready_task(Some(&git), dir.path(), a, t, None, &clock).unwrap();
        assert!(
            matches!(made.events.as_slice(), [ProjectEvent::BranchCreated(b)] if b.base == git.resolve("main").unwrap()),
            "the branch starts from main: {:?}",
            made.events
        );
        let work = git.task_worktree_path(a, t);
        std::fs::write(work.join("w.txt"), "work\n").unwrap();
        sh(dir.path(), &["merge", "-q", "--no-edit", "side"]);
        let again = ready_task(Some(&git), dir.path(), a, t, Some(None), &clock).unwrap();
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
