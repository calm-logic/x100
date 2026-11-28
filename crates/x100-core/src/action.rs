//! Actions: what an agent wants to do, with its classification and decision. Every daemon tool call
//! is an action, and so are commands a harness's permission hook stops, network egress, and branch
//! merges.

use serde::{Deserialize, Serialize};

use crate::id::{ActionId, AgentId, DriverId, OneOffCallId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::tool::ToolCall;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Action {
    pub id: ActionId,
    /// The agent that wants it done, or for a merge, the agent whose acceptance causes it.
    pub agent: AgentId,
    pub request: Request,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
// `Tool` carries the full `ToolCall` payload and is the common variant; boxing it would churn
// exhaustive matches across every crate without reducing JSON size.
#[allow(clippy::large_enum_variant)]
pub enum Request {
    /// A call to one of the daemon's tools, from the driver at whose address it arrived.
    Tool { driver: DriverId, call: ToolCall },
    /// A command a harness's permission hook stopped. On Approve it is allowed once, for this
    /// agent.
    Command { driver: DriverId, command: String },
    /// A request out of the sandbox through the proxy.
    Egress {
        driver: DriverId,
        host: String,
        method: String,
    },
    /// Merging the assignee's branch into the delegator's when a task is accepted, or the CEO's
    /// into main.
    Merge { task: TaskId },
}

/// What an Approve of a command or a request out lets through once: exactly the same command, or
/// exactly the same host and method, whichever driver sends it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permit {
    Command(String),
    Egress { host: String, method: String },
}

impl Permit {
    /// A tool call is carried out by the daemon and a merge is done, so neither leaves a permit.
    pub fn of(request: &Request) -> Option<Permit> {
        match request {
            Request::Command { command, .. } => Some(Permit::Command(command.clone())),
            Request::Egress { host, method, .. } => Some(Permit::Egress {
                host: host.clone(),
                method: method.clone(),
            }),
            Request::Tool { .. } | Request::Merge { .. } => None,
        }
    }
}

/// A host as the gate compares it: no port, no trailing dot, lower case.
pub fn normal_host(host: &str) -> String {
    let host = host.trim().to_lowercase();
    let host = host.rsplit_once(':').map_or(host.as_str(), |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            &host
        }
    });
    host.trim_end_matches('.').to_owned()
}

/// The kinds the gate's rules know. Anything else is `Other`, which the classifier labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    DeleteData,
    DeployToProduction,
    Spend,
    SendOutside,
    ChangeCredentials,
    ForcePush,
    /// Any change to the team after the first, held whatever the level, but for
    /// [`ActionKind::TeamChangeByChief`].
    TeamChange,
    /// A team change the project lets the chief apply itself, from a reflection and within the
    /// gate's bounds. It waits only where the level holds its risk.
    TeamChangeByChief,
    Merge,
    /// Showing the project's sandboxes a path of the builder's outside the project, which an
    /// agent asked for. Held whatever the level: only the builder grants a path.
    PathAccess,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Classification {
    pub kind: ActionKind,
    pub risk: Risk,
    pub by: ClassifiedBy,
    /// Why, in a sentence the builder sees on a held action.
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassifiedBy {
    Rules,
    Classifier(OneOffCallId),
}

/// The builder's "Ask me about" setting: which actions wait for the builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskMeAbout {
    Nothing,
    HighRiskOnly,
    MediumAndUp,
    EveryDecision,
}

impl AskMeAbout {
    /// Whether an action at `risk` waits for the builder at this setting.
    pub fn holds(self, risk: Risk) -> bool {
        match self {
            AskMeAbout::Nothing => false,
            AskMeAbout::HighRiskOnly => risk == Risk::High,
            AskMeAbout::MediumAndUp => risk >= Risk::Medium,
            AskMeAbout::EveryDecision => true,
        }
    }
}

/// The builder's answer to a held action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approved,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionState {
    Proposed,
    Classified,
    Allowed,
    Held,
    Approved,
    Denied,
    CarriedOut,
    Failed,
}

impl ActionState {
    pub const INITIAL: ActionState = ActionState::Proposed;

    pub fn name(self) -> &'static str {
        match self {
            ActionState::Proposed => "Proposed",
            ActionState::Classified => "Classified",
            ActionState::Allowed => "Allowed",
            ActionState::Held => "Held",
            ActionState::Approved => "Approved",
            ActionState::Denied => "Denied",
            ActionState::CarriedOut => "CarriedOut",
            ActionState::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionEvent {
    Classified(Classification),
    Allowed,
    Held,
    Approved,
    Denied,
    CarriedOut,
    Failed { error: String },
}

impl ActionEvent {
    pub fn name(&self) -> &'static str {
        match self {
            ActionEvent::Classified(_) => "Classified",
            ActionEvent::Allowed => "Allowed",
            ActionEvent::Held => "Held",
            ActionEvent::Approved => "Approved",
            ActionEvent::Denied => "Denied",
            ActionEvent::CarriedOut => "CarriedOut",
            ActionEvent::Failed { .. } => "Failed",
        }
    }
}

/// How an action that went ahead ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    CarriedOut,
    Failed { error: String },
}

impl Ended {
    pub fn of(error: Option<String>) -> Ended {
        match error {
            None => Ended::CarriedOut,
            Some(error) => Ended::Failed { error },
        }
    }

    fn event(&self) -> ActionEvent {
        match self {
            Ended::CarriedOut => ActionEvent::CarriedOut,
            Ended::Failed { error } => ActionEvent::Failed {
                error: error.clone(),
            },
        }
    }
}

/// A request out of the sandbox that the rule table let through at low risk, recorded as one
/// event once it ended. Every other action is recorded step by step. Nothing was asked of the
/// builder or the decision model and no approval was used, so the steps between would say nothing
/// this does not, and a package install sends hundreds of these.
///
/// The risk is Low and the rating the rules', by what this is, so neither is stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RoutineEgress {
    pub action: ActionId,
    pub agent: AgentId,
    pub driver: DriverId,
    pub host: String,
    pub method: String,
    /// The rule's kind of action.
    pub kind: ActionKind,
    /// The rule's words, its id and what it matched, as the gate rated it.
    pub why: String,
    pub ended: Ended,
}

impl RoutineEgress {
    /// The one record of `action`, let through as `rated` and ended as `ended`, if it is routine:
    /// a request out that the rules rated Low. `None` for anything else.
    pub fn of(action: &Action, rated: &Classification, ended: Ended) -> Option<Self> {
        let Request::Egress {
            driver,
            host,
            method,
        } = &action.request
        else {
            return None;
        };
        (rated.by == ClassifiedBy::Rules && rated.risk == Risk::Low).then(|| RoutineEgress {
            action: action.id,
            agent: action.agent,
            driver: *driver,
            host: host.clone(),
            method: method.clone(),
            kind: rated.kind,
            why: rated.why.clone(),
            ended,
        })
    }

    pub fn proposed(&self) -> Action {
        Action {
            id: self.action,
            agent: self.agent,
            request: Request::Egress {
                driver: self.driver,
                host: self.host.clone(),
                method: self.method.clone(),
            },
        }
    }

    /// The steps the action took after it was proposed, which the fold puts through the action
    /// machine as it would the separate events.
    pub fn steps(&self) -> [ActionEvent; 3] {
        let rated = Classification {
            kind: self.kind,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: self.why.clone(),
        };
        [
            ActionEvent::Classified(rated),
            ActionEvent::Allowed,
            self.ended.event(),
        ]
    }
}

/// The action machine. Proposed → Classified → Allowed, or Held → Approved or Denied. Allowed or
/// Approved → Carried out or Failed. Only an Allowed or Approved action is ever carried out.
pub fn next(state: &ActionState, event: &ActionEvent) -> Result<ActionState, Rejected> {
    use ActionEvent as E;
    use ActionState as S;
    let next = match (state, event) {
        (S::Proposed, E::Classified(_)) => Some(S::Classified),
        (S::Classified, E::Allowed) => Some(S::Allowed),
        (S::Classified, E::Held) => Some(S::Held),
        (S::Held, E::Approved) => Some(S::Approved),
        (S::Held, E::Denied) => Some(S::Denied),
        (S::Allowed | S::Approved, E::CarriedOut) => Some(S::CarriedOut),
        (S::Allowed | S::Approved, E::Failed { .. }) => Some(S::Failed),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Action,
        state: state.name(),
        event: event.name(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_me_about_holds_what_the_setting_names() {
        use AskMeAbout::*;
        use Risk::*;
        let held = |level: AskMeAbout| [Low, Medium, High].map(|r| level.holds(r));
        assert_eq!(held(Nothing), [false, false, false]);
        assert_eq!(held(HighRiskOnly), [false, false, true]);
        assert_eq!(held(MediumAndUp), [false, true, true]);
        assert_eq!(held(EveryDecision), [true, true, true]);
    }
}
