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
    Tool {
        driver: DriverId,
        call: ToolCall,
    },
    /// A command a harness's permission hook stopped. On Approve it is allowed once, for this
    /// agent.
    Command {
        driver: DriverId,
        command: String,
    },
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
    EnvironmentHttp(Box<crate::environment::http::HttpOperation>),
    /// Merging the assignee's branch into the delegator's when a task is accepted, or the CEO's
    /// into main.
    Merge {
        task: TaskId,
    },
}

/// What git's smart HTTP a request out is: a fetch or clone (`git-upload-pack`) or a push
/// (`git-receive-pack`), or a request whose path does not decode cleanly, which could be either
/// and is not guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitService {
    Fetch,
    Push,
    Unclear,
}

/// Safe read methods for ordinary HTTP traffic.
pub fn http_is_read(method: &str) -> bool {
    ["GET", "HEAD", "OPTIONS"]
        .iter()
        .any(|m| method.eq_ignore_ascii_case(m))
}

/// Whether the request is a read, taking git's smart HTTP service into account.
pub fn egress_is_read(method: &str, git: Option<GitService>) -> bool {
    match git {
        Some(service) => service == GitService::Fetch,
        None => http_is_read(method),
    }
}

/// The headers of a request that git's smart HTTP sets, as the proxy sees them, for
/// [`git_service`]: each one's every value, joined, with bytes that are not visible ASCII read
/// in place. Read there and kept nowhere.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitHeaders<'a> {
    pub content_type: Option<&'a str>,
    pub accept: Option<&'a str>,
}

/// The longest path an egress line keeps, in characters; a longer one ends in `…`.
const PATH_KEPT: usize = 200;

/// What a segment that looks like a secret is shown as.
const CUT: &str = "<cut>";

/// A request target as the log and the gate keep it: the path as sent, without the query string
/// or fragment, which may carry a token, and without the scheme, user information and host an
/// absolute target starts with, with what looks like a secret in it cut (see [`cut_secrets`]),
/// and cut at [`PATH_KEPT`] characters.
pub fn egress_path(target: &str) -> String {
    let path = cut_secrets(path_of(target));
    if path.chars().count() <= PATH_KEPT {
        return path;
    }
    let mut cut: String = path.chars().take(PATH_KEPT).collect();
    cut.push('\u{2026}');
    cut
}

/// The path of a request target, as sent: no scheme, user information or host, query or fragment.
fn path_of(target: &str) -> &str {
    // The query and fragment go first: a URL inside them is no part of the path, and an absolute
    // target starts with a scheme and nothing else before its `://`.
    let target = target.split(['?', '#']).next().unwrap_or_default();
    match target.split_once("://") {
        Some((scheme, after))
            if !scheme.is_empty()
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            after.find('/').map_or("", |i| &after[i..])
        }
        _ => target,
    }
}

/// Some services take a secret in the path itself, which an agent holding its own secret would
/// send there: a webhook's last segment (`/services/T…/B…/<secret>` at Slack,
/// `/api/webhooks/<id>/<token>` at Discord) and a bot's token (`/bot<id>:<token>/…` at Telegram).
/// Those are cut, and so is any segment that looks like a token: 24 characters or more, letters
/// and digits both, and close to random (over 3.5 bits a character), which cuts a commit's name
/// too. A vault credential is still a reference in the path when it is read, so never a value.
pub fn cut_secrets(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let named: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    let webhook = named.first() == Some(&"services")
        || named
            .iter()
            .any(|p| p.eq_ignore_ascii_case("webhooks") || p.eq_ignore_ascii_case("hooks"));
    let last = parts.iter().rposition(|p| !p.is_empty());
    parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            if let Some(rest) = part.strip_prefix("bot")
                && rest.contains(':')
            {
                format!("bot{CUT}")
            } else if (webhook
                && Some(i) == last
                && named.len() >= 3
                && !part.eq_ignore_ascii_case("hooks")
                && !part.eq_ignore_ascii_case("webhooks"))
                || looks_like_token(part)
            {
                CUT.to_owned()
            } else {
                (*part).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn looks_like_token(segment: &str) -> bool {
    let chars: Vec<char> = segment.chars().collect();
    if chars.len() < 24
        || !chars.iter().any(char::is_ascii_alphabetic)
        || !chars.iter().any(char::is_ascii_digit)
    {
        return false;
    }
    let mut counts = std::collections::HashMap::new();
    for c in &chars {
        *counts.entry(*c).or_insert(0u32) += 1;
    }
    let n = chars.len() as f64;
    let entropy: f64 = counts
        .values()
        .map(|&k| {
            let p = f64::from(k) / n;
            -p * p.log2()
        })
        .sum();
    entropy > 3.5
}

/// `text` with its percent-escapes decoded, or `None` when one is broken or what they decode to
/// is not UTF-8: such a path could name anything a server makes of it.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What git's smart HTTP a request is, from its path as a server would read it and from git's own
/// headers, the higher risk winning where they disagree. The path is percent-decoded, its empty
/// segments dropped (so `//` and a trailing `/` count for nothing) and each segment's `;params`
/// cut, then named by its last segment, or for the discovery (`info/refs`) by its query's
/// `service`, read here and kept nowhere. A POST whose `Content-Type` is git's push request is a
/// push whatever its path, and so is a request that asks for git's push advertisement. git's
/// fetch headers alone never make a request a fetch, since a fetch is ruled lower than the row
/// its host and method would find. A path that does not decode is [`GitService::Unclear`].
pub fn git_service(target: &str, headers: GitHeaders<'_>) -> Option<GitService> {
    let rest = match target.split_once("://") {
        Some((_, after)) => after.find('/').map_or("", |i| &after[i..]),
        None => target,
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.split('#').next().unwrap_or_default();
    // A server whose routes ignore case would take `GIT-RECEIVE-PACK` as git's own.
    let by_name = |name: &str| match name.to_ascii_lowercase().as_str() {
        "git-upload-pack" => Some(GitService::Fetch),
        "git-receive-pack" => Some(GitService::Push),
        _ => None,
    };
    let by_path = match percent_decoded(path) {
        None => Some(GitService::Unclear),
        Some(decoded) => {
            let segments: Vec<&str> = decoded
                .split('/')
                .map(|s| s.split(';').next().unwrap_or_default())
                .filter(|s| !s.is_empty())
                .collect();
            match segments.as_slice() {
                [.., "info", "refs"] => {
                    let service = query
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("service="))
                        .map(percent_decoded);
                    match service {
                        Some(None) => Some(GitService::Unclear),
                        Some(Some(name)) => by_name(&name),
                        None => None,
                    }
                }
                [.., last] => by_name(last),
                [] => None,
            }
        }
    };
    let header = |value: Option<&str>, push: &str| {
        value.is_some_and(|v| v.to_ascii_lowercase().contains(push))
    };
    let pushes = header(
        headers.content_type,
        "application/x-git-receive-pack-request",
    ) || header(
        headers.accept,
        "application/x-git-receive-pack-advertisement",
    );
    match by_path {
        Some(GitService::Push) | Some(GitService::Unclear) => by_path,
        _ if pushes => Some(GitService::Push),
        other => other,
    }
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
    EnvironmentHttp(String),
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
            Request::EnvironmentHttp(operation) => {
                Some(Permit::EnvironmentHttp(operation.fingerprint.clone()))
            }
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
    pub(crate) const INITIAL: ActionState = ActionState::Proposed;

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
    Refused { error: String },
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
            ActionEvent::Refused { .. } => "Refused",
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
        (S::Allowed | S::Approved, E::Failed { .. })
        | (S::Classified | S::Held, E::Refused { .. }) => Some(S::Failed),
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
    use super::{GitHeaders, GitService, cut_secrets, egress_line, egress_path, git_service};

    /// A push is told however its path is spelled for a server that normalises it, and from
    /// git's own headers whatever its path; a path that does not decode is not guessed at; git's
    /// fetch headers alone never lower a request to a fetch.
    #[test]
    fn a_push_is_told_from_a_normalised_path_and_from_gits_headers() {
        let none = GitHeaders::default();
        for (target, git) in [
            ("/o/r.git/git%2Dreceive-pack", Some(GitService::Push)),
            ("/o/r.git/git%2dreceive%2Dpack", Some(GitService::Push)),
            ("/o/r.git/git-receive-pack/", Some(GitService::Push)),
            ("/o/r.git//git-receive-pack", Some(GitService::Push)),
            ("/o/r.git/git-receive-pack;x=1", Some(GitService::Push)),
            (
                "/o/r.git/info/refs/?service=git%2Dreceive-pack",
                Some(GitService::Push),
            ),
            ("/o/r.git/git%2Dupload-pack", Some(GitService::Fetch)),
            // A server whose routes ignore case takes these as git's own.
            ("/o/r.git/GIT-RECEIVE-PACK", Some(GitService::Push)),
            ("/o/r.git/Git-Receive-Pack", Some(GitService::Push)),
            (
                "/o/r.git/info/refs?service=GIT-RECEIVE-PACK",
                Some(GitService::Push),
            ),
            ("/o/r.git/GIT-UPLOAD-PACK", Some(GitService::Fetch)),
            ("/o/r.git/git%ZZreceive-pack", Some(GitService::Unclear)),
            ("/o/%FF%FE/x", Some(GitService::Unclear)),
            (
                "/o/r.git/info/refs?service=git%Z",
                Some(GitService::Unclear),
            ),
            ("/repos/o/r/issues", None),
        ] {
            assert_eq!(git_service(target, none), git, "{target}");
        }
        let push = GitHeaders {
            content_type: Some("application/x-git-receive-pack-request"),
            accept: None,
        };
        assert_eq!(
            git_service("/repos/o/r/issues", push),
            Some(GitService::Push)
        );
        assert_eq!(
            git_service("/o/r.git/git-upload-pack", push),
            Some(GitService::Push),
            "the higher risk wins"
        );
        let advert = GitHeaders {
            content_type: None,
            accept: Some("application/x-git-receive-pack-advertisement"),
        };
        assert_eq!(git_service("/anything", advert), Some(GitService::Push));
        let fetch = GitHeaders {
            content_type: Some("application/x-git-upload-pack-request"),
            accept: None,
        };
        assert_eq!(git_service("/repos/o/r/issues", fetch), None);
    }

    /// A secret an agent sends in a path itself is cut from the line: a webhook's last segment,
    /// a Telegram bot's token, and anything long and close to random.
    #[test]
    fn secrets_in_a_path_are_cut() {
        for (path, kept) in [
            (
                "/services/T00000000/B00000000/XXXXXXXXXXXXXXXXXXXXXXXX",
                "/services/T00000000/B00000000/<cut>",
            ),
            (
                "/api/webhooks/123456789012345678/abc-DEF_ghi",
                "/api/webhooks/123456789012345678/<cut>",
            ),
            (
                "/bot123456:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw/sendMessage",
                "/bot<cut>/sendMessage",
            ),
            (
                "/v1/charges/sk9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c",
                "/v1/charges/<cut>",
            ),
            ("/o/r.git/git-upload-pack", "/o/r.git/git-upload-pack"),
            ("/repos/o/r/issues", "/repos/o/r/issues"),
            ("/left-pad", "/left-pad"),
        ] {
            assert_eq!(cut_secrets(path), kept, "{path}");
            assert_eq!(egress_path(&format!("{path}?q=1")), kept, "{path}");
        }
    }

    /// What an egress line keeps of a request target: the path, never the query, the fragment
    /// or the address before it, where a token may be.
    #[test]
    fn a_url_in_the_query_or_fragment_is_no_part_of_the_path() {
        assert_eq!(egress_path("/other?next=https://h.test/log"), "/other");
        assert_eq!(egress_path("/other#https://h.test/log"), "/other");
        assert_eq!(egress_path("https://h.test/a?next=http://x.test/log"), "/a");
        // Only a scheme makes a target absolute: a `://` inside a path is part of it.
        assert_eq!(
            egress_path("/proxy/https://h.test/log"),
            "/proxy/https://h.test/log"
        );
    }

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
            assert_eq!(git_service(target, GitHeaders::default()), git, "{target}");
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
