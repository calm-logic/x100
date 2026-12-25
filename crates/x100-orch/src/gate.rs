use x100_core::action::{Action, ActionEvent, Ended, Request, RoutineEgress};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::ActionId;
use x100_core::party::Actor;
use x100_gate::{Ruling, Verdict};

use crate::ctx::{Events, git_of};

pub(crate) fn rule(state: &ProjectState, action: &Action) -> Ruling {
    let workspace = workspace(state, action);
    match x100_gate::assess(state, action, workspace.as_deref()) {
        Verdict::Ruled(ruling) => ruling,
        Verdict::Ask(pending) => {
            let why = "a tool call or a merge is never put to the decision model".into();
            let asked = x100_gate::Asked::NoAnswer { call: None, why };
            pending.resolve(
                asked,
                x100_core::money::Percent::new(100).expect("a percentage"),
            )
        }
    }
}

pub(crate) fn workspace(state: &ProjectState, action: &Action) -> Option<String> {
    let lease = match &action.request {
        Request::Tool { lease, .. }
        | Request::Command { lease, .. }
        | Request::Egress { lease, .. } => Some(*lease),
        Request::Merge { .. } => None,
        Request::EnvironmentHttp(op) => Some(op.lease),
        Request::Remote(op) => Some(op.lease),
    };
    let run = lease.and_then(|d| state.lease(d)?.run.branched());
    git_of(state).map(|g| {
        crate::branches::worktree_dir(&g, action.agent, run)
            .display()
            .to_string()
    })
}

pub(crate) fn proposed(action: &Action, ruling: &Ruling) -> Events {
    let mut events = vec![proposal(action)];
    events.extend(ruled(action.id, ruling));
    events
}

pub(crate) fn proposal(action: &Action) -> (Actor, ProjectEvent) {
    let by = match action.request {
        Request::Merge { .. } => Actor::Daemon,
        _ => Actor::Agent(action.agent),
    };
    (by, ProjectEvent::ActionProposed(action.clone()))
}

pub(crate) fn ruled(action: ActionId, ruling: &Ruling) -> Events {
    let event = |event| (Actor::Daemon, ProjectEvent::Action { action, event });
    vec![
        event(ActionEvent::Classified(ruling.classification().clone())),
        event(if ruling.is_held() {
            ActionEvent::Held
        } else {
            ActionEvent::Allowed
        }),
    ]
}

pub(crate) fn finished(action: ActionId, error: Option<String>) -> (Actor, ProjectEvent) {
    let event = match error {
        None => ActionEvent::CarriedOut,
        Some(error) => ActionEvent::Failed { error },
    };
    (Actor::Daemon, ProjectEvent::Action { action, event })
}

pub(crate) fn routine(action: &Action, ruling: &Ruling) -> Option<RoutineEgress> {
    match ruling {
        Ruling::Allow(rated) => RoutineEgress::of(action, rated, Ended::CarriedOut),
        Ruling::Hold(_) => None,
    }
}

pub(crate) fn routine_ended(
    routine: RoutineEgress,
    error: Option<String>,
) -> (Actor, ProjectEvent) {
    let by = Actor::Agent(routine.agent);
    let ended = Ended::of(error);
    (
        by,
        ProjectEvent::RoutineEgress(RoutineEgress { ended, ..routine }),
    )
}

pub(crate) fn held_words(action: ActionId, why: &str, again: &str) -> String {
    format!(
        "x100 is holding this for the builder's decision, as action {action}: {why} Nothing was \
         done. The decision on action {action} reaches your inbox: `wait` for it, or carry on with \
         other work. {again}"
    )
}

pub(crate) fn on_approve(request: &Request) -> &'static str {
    match request {
        Request::Tool { .. } | Request::EnvironmentHttp(_) | Request::Remote(_) => {
            "If the builder approves, x100 carries the call out for you and tells you its result."
        }
        Request::Command { .. } => {
            "If the builder approves, run exactly the same command once more and it is allowed, \
             once."
        }
        Request::Egress { private, .. } if !private.is_empty() => {
            "If the builder approves, send exactly the same request once more. The project may reach \
             that host at that address from then on."
        }
        Request::Egress { .. } => {
            "If the builder approves, send exactly the same request once more and it goes \
             through, once."
        }
        Request::Merge { .. } => "If the builder approves, the merge is done.",
    }
}
