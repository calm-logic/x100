use std::sync::Arc;

use x100_core::action::{Action, Request, RoutineEgress};
use x100_core::id::{ActionId, AgentId};
use x100_core::run::Lease;
use x100_gate::{AllowedOnce, Asked, Pending, Ruling, Verdict};
use x100_harness::{Decision, PermissionRequest};

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::ids::new_id;
use crate::store::blocking;
use crate::{gate, oneoff};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LetOut {
    Granted,
    Routine(Box<RoutineEgress>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Admitted {
    Go(ActionId),
    Refused {
        action: Option<ActionId>,
        why: String,
    },
}

enum First {
    Done(Admitted),
    Ask(Box<(Action, Pending)>),
}

pub(crate) async fn admit(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    agent: AgentId,
    request: Request,
) -> Admitted {
    let first = {
        let (shared, ctx) = (Arc::clone(shared), Arc::clone(ctx));
        blocking(move || rules(&shared, &ctx, agent, request)).await
    };
    let (action, pending) = match first {
        Ok(First::Done(admitted)) => return admitted,
        Ok(First::Ask(asked)) => *asked,
        Err(e) => return unrecorded(e),
    };
    let (asked, mut events) = match action.request {
        Request::Egress { lease, .. } | Request::Command { lease, .. } => {
            oneoff::classify(shared, ctx, pending.question(), lease).await
        }
        Request::Tool { .. }
        | Request::Merge { .. }
        | Request::EnvironmentHttp(_)
        | Request::Remote(_) => {
            let why = "only requests out and commands are put to the decision model".into();
            (Asked::NoAnswer { call: None, why }, Vec::new())
        }
    };
    let rating = pending.classify(asked, (shared.settings)().decision_threshold);
    let ctx = Arc::clone(ctx);
    match blocking(move || {
        let writer = ctx.writer();
        let ruling = writer.read(|state| Ruling::now(state, rating));
        events.extend(gate::ruled(action.id, &ruling));
        let admitted = answer_for(&action, &ruling);
        if let Admitted::Go(id) = admitted
            && matches!(action.request, Request::Command { .. })
        {
            events.push(gate::finished(id, None));
        }
        writer.append(events).map(|_| admitted)
    })
    .await
    {
        Ok(admitted) => admitted,
        Err(e) => unrecorded(e.to_string()),
    }
}

pub(crate) async fn hook(
    (shared, ctx, agent, lease): (&Arc<Shared>, &Arc<ProjectCtx>, AgentId, Lease),
    request: &PermissionRequest,
) -> Decision {
    let command = match request.input.get("command").and_then(|c| c.as_str()) {
        Some(command) => command.to_owned(),
        None => format!("{} {}", request.tool, request.input),
    };
    match admit(shared, ctx, agent, Request::Command { lease, command }).await {
        Admitted::Go(_) => Decision::Allow,
        Admitted::Refused { why, .. } => Decision::Deny { reason: why },
    }
}

fn rules(
    shared: &Shared,
    ctx: &ProjectCtx,
    agent: AgentId,
    request: Request,
) -> Result<First, String> {
    let w = ctx.writer();
    if w.read(|s| s.agent(agent).is_none()) {
        return Ok(First::Done(Admitted::Refused {
            action: None,
            why: "x100 refused this: the agent it came from is not on the team".into(),
        }));
    }
    let command = matches!(request, Request::Command { .. });
    if let Some(granted) = w.read(|s| grant(shared, s, agent, &request)) {
        if command {
            w.append(vec![gate::finished(granted, None)])
                .map_err(|e| e.to_string())?;
        } else {
            shared
                .in_flight
                .lock()
                .expect("in-flight lock")
                .insert(granted, LetOut::Granted);
        }
        return Ok(First::Done(Admitted::Go(granted)));
    }
    let action = Action {
        id: new_id(w.clock(), ActionId::new),
        agent,
        request,
    };
    let workspace = w.read(|s| gate::workspace(s, &action));
    let settings = (shared.settings)();
    let verdict = match w.read(|s| x100_gate::assess(s, &action, workspace.as_deref())) {
        Verdict::Ask(pending) if settings.active_decision_model().is_none() => {
            Verdict::Ruled(pending.resolve(Asked::NotConnected, settings.decision_threshold))
        }
        verdict => verdict,
    };
    match verdict {
        Verdict::Ruled(ruling) => {
            if let Some(routine) = gate::routine(&action, &ruling) {
                shared
                    .in_flight
                    .lock()
                    .expect("in-flight lock")
                    .insert(action.id, LetOut::Routine(Box::new(routine)));
                return Ok(First::Done(Admitted::Go(action.id)));
            }
            let mut events = gate::proposed(&action, &ruling);
            let admitted = answer_for(&action, &ruling);
            if command && admitted == Admitted::Go(action.id) {
                events.push(gate::finished(action.id, None));
            }
            w.append(events).map_err(|e| e.to_string())?;
            Ok(First::Done(admitted))
        }
        Verdict::Ask(pending) => {
            w.append(vec![gate::proposal(&action)])
                .map_err(|e| e.to_string())?;
            Ok(First::Ask(Box::new((action, pending))))
        }
    }
}

fn grant(
    shared: &Shared,
    state: &x100_core::fold::ProjectState,
    agent: AgentId,
    request: &Request,
) -> Option<ActionId> {
    let in_flight = shared.in_flight.lock().expect("in-flight lock");
    if let Request::Egress { host, private, .. } = request
        && !state.private_approved(host, private)
    {
        return None;
    }
    let mut once = AllowedOnce::for_request(state, agent, request);
    let task = state.current_task(agent).map(|t| t.task.id);
    while let Some(granted) = once.take(agent, task, request) {
        if !in_flight.contains_key(&granted) {
            return Some(granted);
        }
    }
    None
}

fn answer_for(action: &Action, ruling: &Ruling) -> Admitted {
    match ruling {
        Ruling::Allow(_) => Admitted::Go(action.id),
        Ruling::Hold(c) => Admitted::Refused {
            action: Some(action.id),
            why: gate::held_words(action.id, &c.why, gate::on_approve(&action.request)),
        },
    }
}

fn unrecorded(error: String) -> Admitted {
    eprintln!("x100: an action could not be recorded, so it is refused: {error}");
    Admitted::Refused {
        action: None,
        why: "x100 refused this: it could not be recorded".into(),
    }
}
