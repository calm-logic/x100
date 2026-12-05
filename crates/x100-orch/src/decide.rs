//! The builder's Approve or Deny of a held action, and what each does, by the kind of request
//! (`x100_gate::resume` says which): a held tool call is carried out by the daemon as the agent;
//! a command or a request out is allowed once, for the agent's next try; a merge is carried on to
//! its landing, or on Deny (the builder's Send back) the task goes back to its assignee. Every
//! decision reaches the agent through its inbox, with what came of it, so it reaches whichever
//! driver the agent has by then.

use x100_core::action::{ActionEvent, ActionState, Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::ActionId;
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::time::Clock;
use x100_gate::{Effect, tell_agent};

use crate::Shared;
use crate::builder::Refused;
use crate::ctx::{Events, ProjectCtx, Writer};
use crate::gate;
use crate::settle::deliver;

const COMMAND_ONCE: &str = "The builder approved it. Run exactly the same command once more and \
     it is allowed, once.";
const EGRESS_ONCE: &str = "The builder approved it. Send exactly the same request once more and \
     it goes through, once.";
const NOT_CARRIED_OUT: &str = "It was not carried out: the daemon stopped before it could be. Ask \
     again if it is still needed.";

/// Records the builder's decision on held action `id` and does what it calls for. Blocks.
pub(crate) fn decide(
    shared: &std::sync::Arc<Shared>,
    ctx: &std::sync::Arc<ProjectCtx>,
    id: ActionId,
    decision: Decision,
) -> Result<(), Refused> {
    let w = ctx.writer();
    let record = w
        .read(|s| s.action(id).cloned())
        .ok_or_else(|| Refused::NotFound(format!("no action {id}")))?;
    if record.state != ActionState::Held {
        return Err(Refused::WrongState(format!(
            "action {id} is {}: only a held action is decided",
            record.state.name()
        )));
    }
    if let Request::EnvironmentHttp(_) = &record.action.request {
        return shared
            .desk
            .decide_environment_http(ctx, &w, record, decision);
    }
    let action = record.action;
    let clock = w.clock();
    let decided = (
        Actor::Builder,
        ProjectEvent::Action {
            action: id,
            event: match decision {
                Decision::Approved => ActionEvent::Approved,
                Decision::Denied => ActionEvent::Denied,
            },
        },
    );
    let tell = |result: Option<&str>| {
        deliver(
            clock,
            action.agent,
            tell_agent(id, decision, result.map(str::to_owned)),
        )
    };
    let events = match x100_gate::resume(&action.request).effect(decision) {
        Effect::RunToolCall => {
            // The desk appends the approval with what came of the call, and tells the agent.
            if let Err(why) = shared.desk.approved(ctx, &w, &action, vec![decided]) {
                eprintln!("x100: the approved action {id} was not carried out: {why}");
            }
            return still_held(&w, id);
        }
        Effect::AllowCommandOnce => vec![decided, tell(Some(COMMAND_ONCE))],
        Effect::AllowEgressOnce => vec![decided, tell(Some(EGRESS_ONCE))],
        Effect::Drop => vec![decided, tell(None)],
        Effect::MergeBranch => {
            let Request::Merge { task } = action.request else {
                unreachable!("only a merge is merged")
            };
            // The approval first, with the change it is of, so the task is plainly being merged
            // while git works; then the merge goes on as far as it can, and its agent hears in
            // its inbox once it lands.
            let approval = w
                .read(|s| crate::merging::approval(s, task))
                .map_err(Refused::Rejected)?;
            let mut events = vec![decided];
            events.extend(approval.map(|approval| {
                (
                    Actor::Builder,
                    ProjectEvent::MergeApproved { task, approval },
                )
            }));
            w.append(events)?;
            let into_main = w.read(|s| crate::tools::MergePlan::of(s, task).is_some());
            let (merged, next) =
                crate::merging::advance(ctx, &w, task, crate::merging::Tell::Inbox);
            if into_main
                && merged.iter().any(|(_, e)| {
                    matches!(
                        e,
                        ProjectEvent::Task {
                            event: x100_core::task::TaskEvent::Merged { .. },
                            ..
                        }
                    )
                })
            {
                crate::integrate::spawn_auto_push(
                    std::sync::Arc::clone(ctx),
                    shared.desk.integrations(),
                    (shared.settings)(),
                );
            }
            if let crate::merging::Next::Check(job) = next {
                drop(w);
                crate::check::spawn(
                    std::sync::Arc::clone(shared),
                    std::sync::Arc::clone(ctx),
                    job,
                );
            }
            return Ok(());
        }
        Effect::SendTaskBack => {
            let Request::Merge { task } = action.request else {
                unreachable!("only a merge sends a task back")
            };
            let events = w
                .read(|s| crate::merging::send_back(s, clock, task, ""))
                .map_err(Refused::WrongState)?;
            w.append(events)?;
            return Ok(());
        }
    };
    w.append(events)?;
    Ok(())
}

/// The decision could not be recorded if the action is still held.
fn still_held(w: &Writer, id: ActionId) -> Result<(), Refused> {
    match w.read(|s| s.action(id).map(|a| a.state)) {
        Some(ActionState::Held) => Err(Refused::Rejected(
            "the decision could not be recorded".into(),
        )),
        _ => Ok(()),
    }
}

/// Approved tool calls a stopped daemon did not finish: each fails, and the agent is told. So does
/// a publish or deploy that was let through and was still going in the background. Run when a
/// project is attached. Approved commands and requests need nothing: they wait, allowed once,
/// for the agent's next try. An approved merge is carried on from where it stands instead, by
/// `merging`, so it lands once or not at all.
pub(crate) fn unfinished(state: &ProjectState, clock: &dyn Clock) -> Events {
    let mut out = Vec::new();
    for record in state.actions() {
        if record.state == ActionState::Allowed && background(&record.action.request) {
            let id = record.action.id;
            out.push(gate::finished(id, Some(NOT_CARRIED_OUT.into())));
            out.push(deliver(
                clock,
                record.action.agent,
                InboxItem::Finished {
                    action: id,
                    result: NOT_CARRIED_OUT.into(),
                },
            ));
            continue;
        }
        if record.state != ActionState::Approved {
            continue;
        }
        let id = record.action.id;
        match &record.action.request {
            Request::Tool { .. } => {}
            Request::Merge { .. }
            | Request::Command { .. }
            | Request::Egress { .. }
            | Request::EnvironmentHttp(_) => continue,
        }
        out.push(gate::finished(id, Some(NOT_CARRIED_OUT.into())));
        out.push(deliver(
            clock,
            record.action.agent,
            tell_agent(id, Decision::Approved, Some(NOT_CARRIED_OUT.into())),
        ));
    }
    out
}

/// A deployment continues after the tool returns and can be left open by a stop.
fn background(request: &Request) -> bool {
    use x100_core::tool::ToolCall;
    matches!(
        request,
        Request::Tool {
            call: ToolCall::Deploy { .. },
            ..
        }
    )
}
