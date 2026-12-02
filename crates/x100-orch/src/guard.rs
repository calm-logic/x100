//! The landing guard. Before a task's work lands on main, x100 reads what the landing would delete
//! of main and who put it there: blame on main along its first parents names the commit that
//! brought each line, a task's squash commit (or the merge an earlier build landed it with),
//! and the log's `Merged` events name the task of each such commit. A landing that deletes more
//! than [`TOLERATED`] lines another task landed, or a whole file another task added, is held for
//! the builder, naming each task, its landing commit and what would go. This is how T-137 was
//! lost: a later branch dropped an earlier task's lines, and nothing looked.
//!
//! An edit is not a deletion: a hunk that puts back as many lines as it takes out deletes none,
//! so a task that rewrites lines another task added lands without a hold. Only what a hunk takes
//! out beyond what it puts in counts.

use std::collections::{BTreeMap, HashMap};

use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::TaskId;
use x100_core::task_search::number_of;
use x100_store::Git;

/// The most lines of one other task's that a landing may delete without a hold. Edits do not
/// count, so what is left is lines removed outright: an unused import, a stale comment, a line
/// that moved within a hunk. Five covers that tidying and holds anything like a lost change,
/// which is tens of lines or a file.
pub(crate) const TOLERATED: u32 = 5;

/// What one landing would delete of another task's work on main.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loss {
    pub task: TaskId,
    /// The commit that landed the lines on main.
    pub landed: CommitId,
    /// Lines deleted outright, edits not counted.
    pub lines: u32,
    /// Files the task added that would be gone.
    pub files: Vec<String>,
    /// A few of the lines, as `file:line: text`.
    pub sample: Vec<String>,
}

/// What `commit`, made on `base`, would delete of other tasks' work beyond what is tolerated.
/// `task` is the landing's own task, whose earlier landings it may change freely.
pub(crate) fn losses(
    git: &Git,
    state: &ProjectState,
    task: TaskId,
    base: &CommitId,
    commit: &CommitId,
) -> Result<Vec<Loss>, String> {
    let landings: HashMap<String, TaskId> = state
        .tasks()
        .flat_map(|t| t.merges.iter().map(move |c| (c.0.clone(), t.task.id)))
        .collect();
    let landings = std::cell::RefCell::new(landings);
    // A landing the log has no `Merged` for, such as one the transition to landings on main
    // made, is the task its message closes.
    let owner = |c: &CommitId| {
        let known = landings.borrow().get(&c.0).copied();
        let found = known.or_else(|| {
            let t = git.message(c).ok().and_then(|m| closes(state, &m));
            if let Some(t) = t {
                landings.borrow_mut().insert(c.0.clone(), t);
            }
            t
        });
        found.filter(|t| *t != task)
    };
    let unread = |e| format!("could not read what the landing deletes: {e}");
    let mut by_task: BTreeMap<TaskId, Loss> = BTreeMap::new();
    let entry = |by_task: &mut BTreeMap<TaskId, Loss>, t: TaskId, landed: &CommitId| {
        by_task.entry(t).or_insert_with(|| Loss {
            task: t,
            landed: landed.clone(),
            lines: 0,
            files: Vec::new(),
            sample: Vec::new(),
        });
    };
    for d in git.dropped(base, commit).map_err(unread)? {
        let blame = git.landed_by(base, &d.file).map_err(unread)?;
        for h in &d.hunks {
            let mut in_hunk: BTreeMap<TaskId, (u32, CommitId, Vec<String>)> = BTreeMap::new();
            for (n, text) in &h.lines {
                let Some(by) = blame.get(*n as usize - 1) else {
                    continue;
                };
                if let Some(t) = owner(by) {
                    let e = in_hunk.entry(t).or_insert((0, by.clone(), Vec::new()));
                    e.0 += 1;
                    if e.2.len() < 3 {
                        e.2.push(format!("{}:{n}: {}", d.file, text.trim()));
                    }
                }
            }
            for (t, (count, landed, sample)) in in_hunk {
                entry(&mut by_task, t, &landed);
                let loss = by_task.get_mut(&t).expect("just added");
                loss.lines += count.min(h.net);
                for s in sample {
                    if loss.sample.len() < 3 {
                        loss.sample.push(s);
                    }
                }
            }
        }
        if d.whole
            && let Some(added) = git.added_by(base, &d.file).map_err(unread)?
            && let Some(t) = owner(&added)
        {
            entry(&mut by_task, t, &added);
            by_task
                .get_mut(&t)
                .expect("just added")
                .files
                .push(d.file.clone());
        }
    }
    let mut held: Vec<Loss> = by_task
        .into_values()
        .filter(|l| l.lines > TOLERATED || !l.files.is_empty())
        .collect();
    held.sort_by_key(|l| number_of(state, l.task));
    Ok(held)
}

/// The task a landing's message says it closes: its "Closes T-<n>" line.
pub(crate) fn closes(state: &ProjectState, message: &str) -> Option<TaskId> {
    let n: usize = message
        .lines()
        .find_map(|l| l.trim().strip_prefix("Closes T-"))?
        .trim()
        .parse()
        .ok()?;
    state
        .opened_tasks()
        .get(n.checked_sub(1)?)
        .map(|t| t.task.id)
}

/// The words of a held landing for the builder: each task whose work would go, its landing
/// commit and what would be deleted, and what the landing's task said of removing it, if it did.
pub(crate) fn words(state: &ProjectState, task: TaskId, losses: &[Loss]) -> String {
    let code =
        |t: TaskId| number_of(state, t).map_or_else(|| t.to_string(), x100_core::task::task_code);
    let title = |t: TaskId| state.task(t).map_or("", |r| r.task.title.as_str());
    let each: Vec<String> = losses
        .iter()
        .map(|l| {
            let short: String = l.landed.0.chars().take(8).collect();
            let mut what = Vec::new();
            if l.lines > 0 {
                what.push(format!("{} lines", l.lines));
            }
            if !l.files.is_empty() {
                what.push(format!("the files it added: {}", l.files.join(", ")));
            }
            let mut s = format!(
                "{} ({}), landed in {short}: {}",
                code(l.task),
                title(l.task),
                what.join(" and ")
            );
            if !l.sample.is_empty() {
                s.push_str(&format!(", such as {}", l.sample.join("; ")));
            }
            s
        })
        .collect();
    let mut out = format!(
        "This landing deletes work other tasks landed on main: {}.",
        each.join(". ")
    );
    match statement(state, task, losses) {
        Some(said) => out.push_str(&format!(
            " The task's ask or report says: \"{said}\". If that is this work, approve to land it."
        )),
        None => out.push_str(
            " Neither the task's ask nor its report says it removes this work. Approve to land \
             it anyway, or send it back.",
        ),
    }
    out
}

/// The sentence of the task's ask or report that says it removes the work: one naming a task it
/// deletes from, or one that says it reverts, removes or lands again.
fn statement(state: &ProjectState, task: TaskId, losses: &[Loss]) -> Option<String> {
    let rec = state.task(task)?;
    let report = match &rec.state {
        x100_core::task::TaskState::InReview(_, r)
        | x100_core::task::TaskState::Promoting(_, r)
        | x100_core::task::TaskState::Done(_, r) => Some(r.summary.as_str()),
        _ => None,
    };
    let names: Vec<String> = losses
        .iter()
        .flat_map(|l| {
            let mut n = vec![l.task.to_string()];
            if let Some(num) = number_of(state, l.task) {
                n.push(x100_core::task::task_code(num));
            }
            n
        })
        .collect();
    let sentences: Vec<&str> = [Some(rec.task.ask.as_str()), report]
        .into_iter()
        .flatten()
        .flat_map(|t| t.split(['\n', '.']))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let verbs = [
        "remove", "revert", "delete", "drop", "re-land", "reland", "undo",
    ];
    let says = |s: &&str| {
        let lower = s.to_lowercase();
        verbs.iter().any(|v| lower.contains(v))
    };
    sentences
        .iter()
        .find(|s| says(s) && names.iter().any(|n| s.contains(n.as_str())))
        .or_else(|| sentences.iter().find(|s| says(s)))
        .map(|s| s.to_string())
}
