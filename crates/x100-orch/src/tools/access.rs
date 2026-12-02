//! `request_access`: an agent asks the builder for a path of theirs outside the project (R16).
//! The gate holds every such call for the builder, and the plan is carried out only on Approve,
//! so the grant it makes is always the builder's.

use x100_core::access::{Access, Found, Given, Grant};
use x100_core::action::ActionState;
use x100_core::event::ProjectEvent;
use x100_core::fold::requested;
use x100_core::party::Actor;

use super::{At, Plan, Refusal};

pub(super) fn request(at: &At, access: Access, asked: Option<&Found>) -> Result<Plan, Refusal> {
    let now = match at.ctx.found {
        Some(Ok(found)) => found,
        Some(Err(why)) => return Err(why.clone()),
        None => return Err("the daemon did not look at the path, so it is not asked for".into()),
    };
    // The builder approves the path the request showed them: one that leads elsewhere by now is
    // not what they approved.
    if let Some(asked) = asked
        && asked.path != now.path
    {
        return Err(format!(
            "the path led to {} when it was asked for and leads to {} now, so it is not granted: \
             ask again",
            asked.path.display(),
            now.path.display()
        ));
    }
    let state = at.state;
    if let Some(g) = state.granted(&now.path, access) {
        return Err(format!(
            "{} is granted already, {} (as {}): it is at the same path in your sandbox",
            now.path.display(),
            g.grant.access.words(),
            g.grant.path.display()
        ));
    }
    if let Some(d) = state.denial(&now.path) {
        return Err(format!(
            "the builder denied a request for {} ({}), so it is not asked for again until the \
             builder names it in a message",
            now.path.display(),
            d.action
        ));
    }
    let waiting = state.actions().find(|r| {
        r.action.id != at.ctx.action
            && r.state == ActionState::Held
            && requested(r).is_some_and(|(_, _, f)| f.path == now.path)
    });
    if let Some(r) = waiting {
        return Err(format!(
            "a request for {} already waits for the builder ({}): its decision reaches your inbox, so `wait` for it",
            now.path.display(),
            r.action.id
        ));
    }
    let grant = Grant {
        path: now.path.clone(),
        kind: now.kind,
        access,
        given: Given::Request {
            action: at.ctx.action,
        },
    };
    let reply = format!(
        "Granted: {} is at the same path, {}, in every sandbox of the project from each agent's \
         next turn, yours included.",
        now.path.display(),
        access.words()
    );
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), ProjectEvent::AccessGranted(grant))],
        reply: Some(reply),
        ..Plan::default()
    })
}
