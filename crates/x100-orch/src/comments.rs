//! Posting a comment, the one rule the builder's comments and the workers' `comment` tool share:
//! comments live on task or specification threads (evidence files redirect to their task's thread,
//! and standalone file comments are refused). Posting alerts:
//! - the task assignee (or line writer) when someone else comments,
//! - the task supervisor/delegator when the assignee comments on their own task,
//! - the chief on specification comments, and
//! - any `@mentioned` workers (by `@agt_...` or `@Role`, or explicit `mentions`).
//!
//! The author is never alerted for their own comment.

use x100_core::agent::AgentState;
use x100_core::comment::{Comment, Line, LineRef, Target, Wrote};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceDraft, EvidenceItem};
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, CommentId, EnvironmentId, EvidenceId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::time::Clock;
use x100_store::Git;

use crate::ctx::Events;
use crate::ids::new_id;
use crate::settle::deliver;

/// Resolves explicit `mentions` and `@Role` / `@agt_...` tokens in `body` to deduplicated live
/// team members.
fn resolve_mentions(state: &ProjectState, body: &str, explicit: &[AgentId]) -> Vec<AgentId> {
    let mut out: Vec<AgentId> = Vec::new();
    let mut add = |id: AgentId| {
        if state
            .agent(id)
            .is_some_and(|a| a.state != AgentState::Retired)
            && !out.contains(&id)
        {
            out.push(id);
        }
    };
    for id in explicit {
        add(*id);
    }
    for token in mention_tokens(body) {
        if let Ok(id) = token.parse::<AgentId>() {
            add(id);
            continue;
        }
        let norm = token.to_lowercase().replace(['-', '_'], " ");
        let compact = token.to_lowercase().replace(['-', '_'], "");
        for a in state.agents() {
            if a.state == AgentState::Retired {
                continue;
            }
            let role_norm = a.role.trim().to_lowercase().replace(['-', '_'], " ");
            if role_norm == norm || role_norm.replace(' ', "") == compact {
                add(a.id);
            }
        }
    }
    out
}

/// The word after each `@` that starts a mention in `body`: an `@` that is not inside a word, then
/// letters, digits, `_` or `-`. Letters are read in any script, so `@Café` is a mention of `Café`.
fn mention_tokens(body: &str) -> Vec<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut tokens = Vec::new();
    let mut skip_to = 0;
    for (i, c) in body.char_indices() {
        if i < skip_to || c != '@' {
            continue;
        }
        let inside_word = body[..i]
            .chars()
            .next_back()
            .is_some_and(|p| p.is_alphanumeric() || p == '_' || p == '.');
        if inside_word {
            continue;
        }
        let start = i + 1;
        let end = body[start..]
            .find(|c: char| !word(c))
            .map_or(body.len(), |j| start + j);
        skip_to = end;
        if end > start {
            tokens.push(&body[start..end]);
        }
    }
    tokens
}

/// Walks up to the nearest live agent if `id` is retired.
fn live_or_ancestor(state: &ProjectState, mut id: AgentId) -> Option<AgentId> {
    let project = state.project()?;
    let live = |a: AgentId| {
        state
            .agent(a)
            .is_some_and(|r| r.state != AgentState::Retired)
    };
    while id != project.ceo && !live(id) {
        id = project.team.parent(id).unwrap_or(project.ceo);
    }
    live(id).then_some(id)
}

/// The events that post `body` on `on` as `by`, with optional atomically attached `evidence`, or
/// why it cannot be posted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post(
    state: &ProjectState,
    clock: &dyn Clock,
    by: Party,
    on: Target,
    body: &str,
    in_reply_to: Option<CommentId>,
    at: Option<Line>,
    explicit_mentions: &[AgentId],
    evidence: &[EvidenceDraft],
) -> Result<(CommentId, Vec<EvidenceId>, Events), String> {
    post_with_options(
        state,
        clock,
        by,
        on,
        body,
        in_reply_to,
        at,
        explicit_mentions,
        evidence,
        false,
        None,
    )
}

/// Like [`post`], with `suppress_wake` allowing a decision model to record a worker's FYI-only
/// comment without waking its recipients (builder comments, attached evidence, and explicit
/// `@mentions` always wake), and `exclude_notify` omitting an agent that will receive a single
/// combined `InboxItem::Report` notification in the same atomic call.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_with_options(
    state: &ProjectState,
    clock: &dyn Clock,
    by: Party,
    on: Target,
    body: &str,
    in_reply_to: Option<CommentId>,
    at: Option<Line>,
    explicit_mentions: &[AgentId],
    evidence: &[EvidenceDraft],
    suppress_wake: bool,
    exclude_notify: Option<AgentId>,
) -> Result<(CommentId, Vec<EvidenceId>, Events), String> {
    let body = body.trim();
    if body.is_empty() {
        return Err("a comment needs some text".into());
    }
    // Rule 1: comments live on tasks or specifications. Evidence files redirect to their task's
    // thread; standalone file comments are refused.
    let on = match on {
        Target::File(f) => match state.file(f) {
            Some(rec) => match &rec.file.evidence {
                Some(ev) if state.task(ev.task).is_some() => Target::Task(ev.task),
                _ => {
                    return Err(
                        "comments are only allowed on tasks and specifications, not standalone files"
                            .into(),
                    );
                }
            },
            None => return Err(format!("there is no file {f} to comment on")),
        },
        Target::SpecItem { spec, item } => {
            let Some(rec) = state.spec(spec) else {
                return Err(format!(
                    "the {spec:?} has not been written yet to comment on"
                ));
            };
            let canonical = if let Some(found) = rec.spec.find_item_by_key(&item) {
                found.key()
            } else if let Ok(found) = rec.spec.resolve_item(None, &item) {
                found.key()
            } else if rec.threads.contains_key(&item) {
                // Keep replies working on an existing thread even if a later revision removed
                // the item from the spec body.
                item
            } else {
                return Err(format!(
                    "there is no line item matching \"{item}\" in the {spec:?} to comment on"
                ));
            };
            Target::SpecItem {
                spec,
                item: canonical,
            }
        }
        Target::Spec(s) => {
            if state.spec_entity(s).is_none() {
                return Err(format!("there is no specification {s} to comment on"));
            }
            Target::Spec(s)
        }
        Target::Task(t) => Target::Task(t),
    };
    let thread = state.thread(on.clone()).ok_or_else(|| match &on {
        Target::Task(t) => format!("there is no task {t} to comment on"),
        Target::File(f) => format!("there is no file {f} to comment on"),
        Target::SpecItem { spec, .. } => {
            format!("the {spec:?} has not been written yet to comment on")
        }
        Target::Spec(s) => format!("there is no specification {s} to comment on"),
    })?;
    if let Some(r) = in_reply_to
        && !thread.iter().filter_map(|e| e.comment()).any(|c| c.id == r)
    {
        return Err(format!("there is no comment {r} in the thread of {on}"));
    }
    let id = new_id(clock, CommentId::new);
    let mut evidence_items: Vec<EvidenceItem> = Vec::with_capacity(evidence.len());
    let mut evidence_ids: Vec<EvidenceId> = Vec::with_capacity(evidence.len());
    if !evidence.is_empty() {
        let Target::Task(task_id) = on else {
            return Err("evidence can only be attached to a comment on a task".into());
        };
        for draft in evidence {
            let summary = draft.summary.trim();
            if summary.is_empty() {
                return Err("evidence needs a summary".into());
            }
            if let Some(f) = draft.file
                && state.file(f).is_none()
            {
                return Err(format!("there is no file {f}"));
            }
            let env_id = match draft.captured_on {
                Some(eid) => {
                    if eid != EnvironmentId::local() && state.environment(eid).is_none() {
                        return Err(format!("there is no environment {eid}"));
                    }
                    eid
                }
                None => EnvironmentId::local(),
            };
            let ev_id = new_id(clock, EvidenceId::new);
            evidence_ids.push(ev_id);
            evidence_items.push(EvidenceItem {
                id: ev_id,
                task: task_id,
                comment: Some(id),
                captured_on: env_id,
                by,
                kind: draft.kind.clone(),
                file: draft.file,
                summary: summary.to_owned(),
            });
        }
    }
    let mentions = resolve_mentions(state, body, explicit_mentions);
    let comment = Comment {
        id,
        on: on.clone(),
        by,
        body: body.to_owned(),
        in_reply_to,
        at: at.map(Box::new),
        mentions: mentions.clone(),
        evidence: evidence_ids.clone(),
        stop: false,
    };
    // Alert assignee (or line writer), supervisor when assignee comments on their own task, chief
    // on spec comments, and all @mentioned workers, excluding the author and deduplicating.
    let mut recipients: Vec<AgentId> = Vec::new();
    let mut notify = |target: AgentId| {
        if let Some(live) = live_or_ancestor(state, target)
            && Party::Agent(live) != by
            && Some(live) != exclude_notify
            && !recipients.contains(&live)
        {
            recipients.push(live);
        }
    };
    if let Some(w) = comment.at.as_ref().and_then(|l| l.writer) {
        notify(w.agent);
    } else {
        match &on {
            Target::Task(t) => {
                let owner = state.comment_route(Target::Task(*t));
                if let Some(o) = owner {
                    if Party::Agent(o) != by {
                        notify(o);
                    } else {
                        // Assignee commented on their own task: alert the task's supervisor/delegator.
                        if let Some(Party::Agent(delegator)) = state
                            .task(*t)
                            .and_then(|r| r.state.assignment())
                            .map(|a| a.delegator)
                        {
                            notify(delegator);
                        } else if let Some(parent) = state.project().and_then(|p| p.team.parent(o))
                        {
                            notify(parent);
                        }
                    }
                }
            }
            Target::SpecItem { .. } | Target::Spec(_) => {
                if let Some(owner) = state.comment_route(on.clone()) {
                    notify(owner);
                }
            }
            Target::File(_) => {}
        }
    }
    for m in &mentions {
        notify(*m);
    }
    let mut events = Vec::with_capacity(evidence_items.len() + 1 + recipients.len());
    // Emit evidence records before the comment so any reader observing Commented already sees
    // every linked EvidenceItem in state.
    for item in evidence_items {
        events.push((by.into(), ProjectEvent::EvidenceRecorded(item)));
    }
    events.push((by.into(), ProjectEvent::Commented(comment)));
    // Builder comments, comments with attached evidence, and comments with explicit @mentions
    // always wake recipients.
    let deliver_wakes =
        !suppress_wake || by == Party::Builder || !mentions.is_empty() || !evidence_ids.is_empty();
    if deliver_wakes {
        for recipient in recipients {
            events.push(deliver(
                clock,
                recipient,
                InboxItem::Comment {
                    on: on.clone(),
                    comment: id,
                },
            ));
        }
    }
    Ok((id, evidence_ids, events))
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

#[cfg(test)]
mod tests {
    use super::mention_tokens;

    #[test]
    fn a_mention_is_read_in_any_script_and_only_where_it_starts_a_word() {
        assert_eq!(mention_tokens("ask @Café first"), ["Café"]);
        assert_eq!(
            mention_tokens("@Ünter and @Zoë-2 and @ümlaut_x"),
            ["Ünter", "Zoë-2", "ümlaut_x"]
        );
        assert_eq!(mention_tokens("@Tech, @Backend."), ["Tech", "Backend"]);
        // An `@` inside an address or a word is not a mention.
        assert!(mention_tokens("mail a@Café.example").is_empty());
        assert!(mention_tokens("a lone @ sign and @").is_empty());
    }
}
