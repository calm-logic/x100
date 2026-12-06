//! Where the gate attaches. Every daemon tool call, every merge, every request out through the
//! proxy and every command a harness's permission hook stops is an [`Action`], classified by the
//! rules of `x100-gate` (and its classifier, for what they do not cover) and either allowed or
//! held for the builder by the project's "Ask me about" level.
//!
//! Tool calls and merges are always settled by the rules, so the desk rules on them under the
//! project's lock. Egress and commands may need the classifier, a call to a decision model,
//! which [`crate::admit`] makes outside the lock.

use x100_core::action::{Action, ActionEvent, Ended, Request, RoutineEgress};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::ActionId;
use x100_core::party::Actor;
use x100_gate::{Ruling, Verdict};

use crate::ctx::{Events, git_of};

/// The rules' ruling on an action they always settle: a tool call or a merge. Should one ever
/// need the classifier, it is held, since an action is never let through for want of an answer.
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

/// The worktree the action's driver works in, its task's or its agent's own, as the path its
/// commands name it by, so a delete inside it is not flagged. `None` before the project has code.
pub(crate) fn workspace(state: &ProjectState, action: &Action) -> Option<String> {
    let driver = match &action.request {
        Request::Tool { driver, .. }
        | Request::Command { driver, .. }
        | Request::Egress { driver, .. } => Some(*driver),
        Request::Merge { .. } => None,
        Request::EnvironmentHttp(op) => Some(op.run),
    };
    let task = driver.and_then(|d| state.driver(d)?.driver.task);
    git_of(state).map(|g| {
        crate::branches::worktree_dir(&g, action.agent, task)
            .display()
            .to_string()
    })
}

/// The action proposed and the gate's ruling on it, as the log records them.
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

/// The classification and the decision to allow or hold.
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

/// A request out the rules let through at low risk, as it is recorded if it is carried out.
/// `None` for any other action, which is recorded step by step.
pub(crate) fn routine(action: &Action, ruling: &Ruling) -> Option<RoutineEgress> {
    match ruling {
        Ruling::Allow(rated) => RoutineEgress::of(action, rated, Ended::CarriedOut),
        Ruling::Hold(_) => None,
    }
}

/// The one event that records a routine request, once its report says how it ended.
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

/// What the agent reads when its action is held, whatever carried it: a tool's reply, a
/// permission hook's denial, or the proxy's refusal. `again` says what an Approve lets it do.
pub(crate) fn held_words(action: ActionId, why: &str, again: &str) -> String {
    format!(
        "x100 is holding this for the builder's decision, as action {action}: {why} Nothing was \
         done. The decision on action {action} reaches your inbox: `wait` for it, or carry on with \
         other work. {again}"
    )
}

/// What Approve does for each kind of request, told to the agent while it is held.
pub(crate) fn on_approve(request: &Request) -> &'static str {
    match request {
        Request::Tool { .. } | Request::EnvironmentHttp(_) => {
            "If the builder approves, x100 carries the call out for you and tells you its result."
        }
        Request::Command { .. } => {
            "If the builder approves, run exactly the same command once more and it is allowed, \
             once."
        }
        Request::Egress { .. } => {
            "If the builder approves, send exactly the same request once more and it goes \
             through, once."
        }
        Request::Merge { .. } => "If the builder approves, the merge is done.",
    }
}
