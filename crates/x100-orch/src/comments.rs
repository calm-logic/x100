//! Posting a comment, the one rule the builder's comments and the agents' `comment` tool share:
//! the comment goes in its target's thread, and the agent that owns the target is told in the
//! same append and woken, unless it wrote the comment itself, so an answer never wakes its own
//! author.

use x100_core::comment::{Comment, Line, LineRef, Target, Wrote};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::CommentId;
use x100_core::id::TaskId;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::time::Clock;
use x100_store::Git;

use crate::ctx::Events;
use crate::ids::new_id;
use crate::settle::deliver;

/// The events that post `body` on `on` as `by`, or why it cannot be posted. A comment `at` a line
/// goes to the line's writer, as [`anchor`] finds it, rather than the target's owner.
pub(crate) fn post(
    state: &ProjectState,
    clock: &dyn Clock,
    by: Party,
    on: Target,
    body: &str,
    in_reply_to: Option<CommentId>,
    at: Option<Line>,
) -> Result<(CommentId, Events), String> {
    let body = body.trim();
    if body.is_empty() {
        return Err("a comment needs some text".into());
    }
    let thread = state.thread(on).ok_or_else(|| match on {
        Target::Task(t) => format!("there is no task {t} to comment on"),
        Target::File(f) => format!("there is no file {f} to comment on"),
    })?;
    if let Some(r) = in_reply_to
        && !thread.iter().filter_map(|e| e.comment()).any(|c| c.id == r)
    {
        return Err(format!("there is no comment {r} in the thread of {on}"));
    }
    let id = new_id(clock, CommentId::new);
    let comment = Comment {
        id,
        on,
        by,
        body: body.to_owned(),
        in_reply_to,
        at: at.map(Box::new),
    };
    let to = match comment.at.as_ref().and_then(|l| l.writer) {
        Some(w) => Some(w.agent),
        None => state.comment_route(on),
    };
    let mut events = vec![(by.into(), ProjectEvent::Commented(comment))];
    if let Some(owner) = to
        && Party::Agent(owner) != by
    {
        events.push(deliver(
            clock,
            owner,
            InboxItem::Comment { on, comment: id },
        ));
    }
    Ok((id, events))
}

/// How many lines either side of a commented line its writer is shown.
const AROUND: usize = 3;

/// The anchor of a comment on line `at` of task `task`'s merge: the line as the merge made ready
/// has it, or for a removed line as the target had it, the lines around it, and who wrote it or
/// removed it. The line must be in the merge made ready now, which is the diff the builder reads.
pub(crate) fn anchor(
    state: &ProjectState,
    git: &Git,
    task: TaskId,
    at: &LineRef,
) -> Result<Line, String> {
    let view = state
        .merge_of(task)
        .ok_or_else(|| format!("task {task} is not waiting to be merged"))?;
    if view.candidate != Some(&at.commit) {
        return Err(format!(
            "task {task}'s merge was made again since that diff was read: read it again and \
             comment on the line there"
        ));
    }
    let base = git
        .first_parent(&at.commit)
        .map_err(|e| format!("could not read the merge: {e}"))?;
    // A removed line is read where it still was: in what the merge goes into.
    let read_at = match (at.removed, &base) {
        (false, _) => &at.commit,
        (true, Some(base)) => base,
        (true, None) => return Err("the merge has no line removed".into()),
    };
    let lines = git
        .file_lines(read_at, &at.file)
        .map_err(|_| format!("the merge has no file {}", at.file))?;
    let index = (at.line as usize)
        .checked_sub(1)
        .filter(|i| *i < lines.len())
        .ok_or_else(|| format!("{} has no line {}", at.file, at.line))?;
    let from = index.saturating_sub(AROUND);
    let to = (index + AROUND + 1).min(lines.len());
    let around = (from..to)
        .map(|i| {
            let mark = if i == index { '>' } else { ' ' };
            format!("{mark} {:>4} {}", i + 1, lines[i])
        })
        .collect::<Vec<_>>()
        .join("\n");
    let (removed, writer) = match (at.removed, &base) {
        (true, Some(base)) => {
            let removing = git
                .removed_in(base, &at.commit, &at.file, at.line)
                .map_err(|e| format!("could not tell what removed that line: {e}"))?
                .ok_or_else(|| {
                    format!(
                        "line {} of {} is not one the merge removes",
                        at.line, at.file
                    )
                })?;
            let writer = changed_by(state, git, task, &removing, base);
            (Some(removing), writer)
        }
        _ => {
            let brought = git
                .blame_line(&at.commit, &at.file, at.line)
                .map_err(|e| format!("could not tell who wrote that line: {e}"))?;
            let writer = match &base {
                // A line the target had before the work is nobody's in it.
                Some(base) if git.is_ancestor(&brought, base).unwrap_or(false) => None,
                Some(base) => changed_by(state, git, task, &brought, base),
                None => None,
            };
            (None, writer)
        }
    };
    Ok(Line {
        file: at.file.clone(),
        line: at.line,
        commit: at.commit.clone(),
        removed,
        text: lines[index].clone(),
        around,
        writer,
    })
}

/// Who made `change`, a commit under task `task`'s merge made ready on `base`, by the branches'
/// history: the walk goes down from `task`, and at each level takes the task under it one of
/// whose merges brought the commit: a merge commit that has it and whose first parent, the
/// branch before that merge, does not. Every merge of a task counts, so a task sent back and
/// merged again is found through the merge that brought the commit, the first or a later one.
/// Where no task under it did, the change was made in the task reached, by its assignee. Every
/// merge since R7 is a merge commit; one an earlier build fast-forwarded stops the walk there, and
/// that task's assignee passes the comment on.
fn changed_by(
    state: &ProjectState,
    git: &Git,
    task: TaskId,
    change: &CommitId,
    base: &CommitId,
) -> Option<Wrote> {
    if git.is_ancestor(change, base).unwrap_or(false) {
        return None;
    }
    let brought_by = |merge: &CommitId| -> bool {
        let before = git.first_parent(merge).ok().flatten();
        git.is_merge(merge).unwrap_or(false)
            && git.is_ancestor(change, merge).unwrap_or(false)
            && before.is_some_and(|b| !git.is_ancestor(change, &b).unwrap_or(true))
    };
    let mut at_task = task;
    // A parent is opened before its children, so the walk always ends.
    while let Some(lower) = state
        .subtasks(at_task)
        .find(|t| t.merges.iter().any(brought_by))
    {
        at_task = lower.task.id;
    }
    state
        .task(at_task)
        .and_then(|t| t.state.assignment())
        .map(|a| Wrote {
            agent: a.assignee,
            task: at_task,
        })
}
