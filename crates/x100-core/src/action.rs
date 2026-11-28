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
        /// The request's path, as [`egress_path`] keeps it: no query, no fragment, nothing of
        /// the address before it. Empty where it is not known, as in a log from before it was
        /// kept.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        path: String,
        /// What git over HTTPS the request is, told from its path and query by [`git_service`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git: Option<GitService>,
    },
    /// Merging the assignee's branch into the delegator's when a task is accepted, or the CEO's
    /// into main.
    Merge { task: TaskId },
}

/// What git's smart HTTP a request out is: a fetch or clone (`git-upload-pack`) or a push
/// (`git-receive-pack`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitService {
    Fetch,
    Push,
}

/// The longest path an egress line keeps, in characters; a longer one ends in `…`.
const PATH_KEPT: usize = 200;

/// A request target as the log and the gate keep it: the path alone, without the query string
/// or fragment, which may carry a token, and without the scheme, user information and host an
/// absolute target starts with. Cut at [`PATH_KEPT`] characters.
pub fn egress_path(target: &str) -> String {
    let rest = match target.split_once("://") {
        Some((_, after)) => after.find('/').map_or("", |i| &after[i..]),
        None => target,
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    if path.chars().count() <= PATH_KEPT {
        return path.to_owned();
    }
    let mut cut: String = path.chars().take(PATH_KEPT).collect();
    cut.push('\u{2026}');
    cut
}

/// What git's smart HTTP `target` is, from its path and, for the discovery request
/// (`info/refs?service=...`), its query, which is read here and kept nowhere.
pub fn git_service(target: &str) -> Option<GitService> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = path.split('#').next().unwrap_or_default();
    let by_name = |name: &str| match name {
        "git-upload-pack" => Some(GitService::Fetch),
        "git-receive-pack" => Some(GitService::Push),
        _ => None,
    };
    if let Some(service) = path.rsplit('/').next().and_then(by_name) {
        return Some(service);
    }
    if path.ends_with("/info/refs") {
        return query
            .split('&')
            .find_map(|kv| kv.strip_prefix("service="))
            .and_then(by_name);
    }
    None
}

/// A request out in words: its method, its path and its host, as every line about it reads.
pub fn egress_line(method: &str, host: &str, path: &str) -> String {
    let method = method.to_uppercase();
    if path.is_empty() {
        format!("{method} {host}")
    } else {
        format!("{method} {path} to {host}")
    }
}

/// A request out as words follow a verb, "send" or "sent": `a GET request to host` where its path
/// is not known, else its method and path, `POST /o/r.git/git-upload-pack to github.com`.
pub fn egress_phrase(method: &str, host: &str, path: &str) -> String {
    if path.is_empty() {
        format!("a {} request to {host}", method.to_uppercase())
    } else {
        egress_line(method, host, path)
    }
}

/// What an Approve of a command or a request out lets through once: exactly the same command, or
/// exactly the same host, method and path, whichever driver sends it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permit {
    Command(String),
    Egress {
        host: String,
        method: String,
        path: String,
    },
}

impl Permit {
    /// A tool call is carried out by the daemon and a merge is done, so neither leaves a permit.
    pub fn of(request: &Request) -> Option<Permit> {
        match request {
            Request::Command { command, .. } => Some(Permit::Command(command.clone())),
            Request::Egress {
                host, method, path, ..
            } => Some(Permit::Egress {
                host: host.clone(),
                method: method.clone(),
                path: path.clone(),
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitService>,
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
            path,
            git,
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
            path: path.clone(),
            git: *git,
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
                path: self.path.clone(),
                git: self.git,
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
    use super::{GitService, egress_line, egress_path, git_service};

    /// What an egress line keeps of a request target: the path, never the query, the fragment
    /// or the address before it, where a token may be.
    #[test]
    fn an_egress_path_keeps_no_query_user_or_host() {
        for (target, path) in [
            ("/o/r.git/git-upload-pack", "/o/r.git/git-upload-pack"),
            (
                "/o/r.git/info/refs?service=git-upload-pack",
                "/o/r.git/info/refs",
            ),
            ("/search?q=x&access_token=s3cret#frag", "/search"),
            ("http://user:s3cret@github.com:8080/o/r?key=s3cret", "/o/r"),
            ("https://github.com", ""),
            ("/a#token=s3cret", "/a"),
        ] {
            assert_eq!(egress_path(target), path, "{target}");
        }
        let long = format!("/{}", "a".repeat(300));
        assert_eq!(egress_path(&long).chars().count(), 201);
        assert!(egress_path(&long).ends_with('\u{2026}'));
    }

    #[test]
    fn git_over_https_is_told_from_its_path_and_service() {
        for (target, git) in [
            ("/o/r.git/git-upload-pack", Some(GitService::Fetch)),
            ("/o/r/git-upload-pack", Some(GitService::Fetch)),
            (
                "/o/r.git/info/refs?service=git-upload-pack",
                Some(GitService::Fetch),
            ),
            ("/o/r.git/git-receive-pack", Some(GitService::Push)),
            (
                "/o/r.git/info/refs?x=1&service=git-receive-pack",
                Some(GitService::Push),
            ),
            ("/o/r.git/info/refs", None),
            ("/repos/o/r/issues", None),
            ("/info/refs?service=other", None),
        ] {
            assert_eq!(git_service(target), git, "{target}");
        }
        assert_eq!(
            egress_line("post", "github.com", "/o/r.git/git-upload-pack"),
            "POST /o/r.git/git-upload-pack to github.com"
        );
        assert_eq!(egress_line("get", "crates.io", ""), "GET crates.io");
    }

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
