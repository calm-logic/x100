//! Posting a comment, the one rule the builder's comments and the agents' `comment` tool share:
//! the comment goes in its target's thread, and the agent that owns the target is told in the
//! same append and woken, unless it wrote the comment itself, so an answer never wakes its own
//! author.

use x100_core::comment::{Comment, Target};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::CommentId;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::time::Clock;

use crate::ctx::Events;
use crate::ids::new_id;
use crate::settle::deliver;

/// The events that post `body` on `on` as `by`, or why it cannot be posted.
pub(crate) fn post(
    state: &ProjectState,
    clock: &dyn Clock,
    by: Party,
    on: Target,
    body: &str,
    in_reply_to: Option<CommentId>,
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
    };
    let mut events = vec![(by.into(), ProjectEvent::Commented(comment))];
    if let Some(owner) = state.comment_route(on)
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
