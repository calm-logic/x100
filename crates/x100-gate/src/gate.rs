//! The two stages and the decision: rules first, the classifier for what they miss, then the
//! builder's "Ask me about" level.

use x100_core::action::{
    Action, ActionKind, AskMeAbout, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::money::Percent;
use x100_core::party::Party;
use x100_core::review::MergeReview;

use crate::classify::{self, Classifier, Pending, Subject};
use crate::command::{self, Reading};
use crate::egress;
use crate::rule::{self, Matched};
use crate::tools;

/// The gate's answer: carry the action out now, or hold it for the builder. One or the other, by
/// construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ruling {
    Allow(Classification),
    Hold(Classification),
}

impl Ruling {
    pub fn new(level: AskMeAbout, classification: Classification) -> Self {
        if holds(level, &classification) {
            Ruling::Hold(classification)
        } else {
            Ruling::Allow(classification)
        }
    }

    pub fn classification(&self) -> &Classification {
        match self {
            Ruling::Allow(c) | Ruling::Hold(c) => c,
        }
    }

    pub fn is_held(&self) -> bool {
        matches!(self, Ruling::Hold(_))
    }
}

/// What the rules could do with an action.
#[derive(Debug)]
pub enum Verdict {
    Ruled(Ruling),
    /// No rule covers it. The caller asks the decision model (see [`Pending::question`]) and
    /// finishes with [`Pending::resolve`]. If it cannot wait for an answer it resolves with
    /// [`crate::Asked::NoAnswer`], which holds the action.
    Ask(Pending),
}

/// Whether an action with this classification waits for the builder at `level`. A change to the
/// team after the first, and a request for a path of the builder's, wait at every level. The
/// chief's own team change under the project's setting is of another kind, and waits only where
/// the level holds its risk.
pub fn holds(level: AskMeAbout, classification: &Classification) -> bool {
    always_held(classification.kind) || level.holds(classification.risk)
}

/// The kinds of action only the builder can let through.
pub fn always_held(kind: ActionKind) -> bool {
    matches!(kind, ActionKind::TeamChange | ActionKind::PathAccess)
}

/// The level in force. A project that cannot be read is asked about everything.
pub(crate) fn level(state: &ProjectState) -> AskMeAbout {
    state
        .project()
        .map_or(AskMeAbout::EveryDecision, |p| p.settings.ask_me_about)
}

/// Applies the rules to `action`. `workspace` is the directory of the agent's own sandbox, so that
/// a delete inside it is not flagged.
pub fn assess(state: &ProjectState, action: &Action, workspace: Option<&str>) -> Verdict {
    let level = level(state);
    let ruled = |m: Matched| Verdict::Ruled(Ruling::new(level, from_rule(&m)));
    match &action.request {
        Request::EnvironmentHttp(op) => {
            use x100_core::environment::EnvironmentPurpose::*;
            let (risk, why) = match (op.read, op.purpose) {
                (true, _) => (
                    Risk::Low,
                    "the capability declares this exact endpoint read-only",
                ),
                (false, Some(Production)) => {
                    (Risk::High, "production environment writes require approval")
                }
                (false, Some(Staging)) => {
                    (Risk::High, "the request can change the staging environment")
                }
                _ => (
                    Risk::Low,
                    "the request can change a development or local environment",
                ),
            };
            let rating = Classification {
                kind: ActionKind::Other,
                risk,
                by: ClassifiedBy::Rules,
                why: why.into(),
            };
            Verdict::Ruled(if !op.read && op.purpose == Some(Production) {
                Ruling::Hold(rating)
            } else {
                Ruling::new(level, rating)
            })
        }
        Request::Tool { call, .. } => {
            let classification = from_rule(&tools::rule(state, action.agent, call, workspace));
            if matches!(call, x100_core::tool::ToolCall::EnvHttp(_)) {
                Verdict::Ruled(Ruling::Hold(classification))
            } else {
                Verdict::Ruled(Ruling::new(level, classification))
            }
        }
        Request::Merge { task } => {
            let m = merge_rule(state, *task);
            Verdict::Ruled(merge_ruling(state, from_rule(&m)))
        }
        Request::Command { command, .. } => match command::read(command, workspace) {
            Reading::Matched(m) => ruled(m),
            Reading::Ordinary => ruled(Matched::of(&rule::CMD_ORDINARY)),
            Reading::Unknown => classify::ask(action, Subject::Command(command), Risk::Low, level),
        },
        Request::Egress {
            host,
            method,
            path,
            git,
            ..
        } => match egress::read(state, host, method, path, *git) {
            egress::Reading::Matched(m) => ruled(m),
            egress::Reading::Unknown { floor } => {
                classify::ask(action, Subject::Egress { host, method, path }, floor, level)
            }
        },
    }
}

/// [`assess`], then the classifier's answer if one is needed, raised a level when its confidence
/// is under `threshold`. A classifier that gives no answer holds the action.
pub fn judge(
    state: &ProjectState,
    action: &Action,
    workspace: Option<&str>,
    classifier: &dyn Classifier,
    threshold: Percent,
) -> Ruling {
    match assess(state, action, workspace) {
        Verdict::Ruled(ruling) => ruling,
        Verdict::Ask(pending) => {
            let asked = classifier.classify(pending.question());
            pending.resolve(asked, threshold)
        }
    }
}

pub(crate) fn from_rule(m: &Matched) -> Classification {
    let why = if m.detail.is_empty() {
        format!("{} [{}]", m.rule.why, m.rule.id)
    } else {
        format!("{} [{}: {}]", m.rule.why, m.rule.id, m.detail)
    };
    Classification {
        kind: m.rule.kind,
        risk: m.rule.risk,
        by: ClassifiedBy::Rules,
        why,
    }
}

/// A delegated task's landing puts its work on main; the builder's task closes on the work its
/// tasks landed.
fn merge_rule(state: &ProjectState, task: TaskId) -> Matched {
    let delegator = state
        .task(task)
        .and_then(|t| t.state.assignment().map(|a| a.delegator));
    match delegator {
        Some(Party::Agent(_)) => Matched::of(&rule::MERGE_BRANCH),
        Some(Party::Builder) => Matched::of(&rule::MERGE_MAIN),
        None => Matched::because(&rule::MERGE_MAIN, "the task is not in the log"),
    }
}

/// Whether a merge waits for the builder is the project's review setting's alone (R7): which
/// merges wait, or, where the builder never chose, what "Ask me about" held before. The rule's
/// rating is kept for the record. A project that cannot be read holds every merge.
fn merge_ruling(state: &ProjectState, mut rated: Classification) -> Ruling {
    let review = state
        .project()
        .map_or(MergeReview::All, |p| p.settings.merge_review());
    if review.holds() {
        rated.why = format!(
            "{} The project's setting has every landing on main wait for your review.",
            rated.why
        );
        Ruling::Hold(rated)
    } else {
        Ruling::Allow(rated)
    }
}
