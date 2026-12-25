use std::net::IpAddr;

use x100_core::action::{
    Action, ActionKind, AskMeAbout, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::money::Percent;
use x100_core::party::Party;

use crate::classify::{self, Classifier, Pending, Subject};
use crate::command::{self, Reading};
use crate::egress;
use crate::rule::{self, Matched};
use crate::tools;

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

    pub fn now(state: &ProjectState, classification: Classification) -> Self {
        Ruling::new(level(state), classification)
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

#[derive(Debug)]
pub enum Verdict {
    Ruled(Ruling),
    Ask(Pending),
}

pub fn holds(level: AskMeAbout, classification: &Classification) -> bool {
    always_held(classification.kind) || level.holds(classification.risk)
}

pub fn always_held(kind: ActionKind) -> bool {
    matches!(kind, ActionKind::PathAccess)
}

pub(crate) fn level(state: &ProjectState) -> AskMeAbout {
    state
        .project()
        .map_or(AskMeAbout::EveryDecision, |p| p.settings.ask_me_about)
}

pub fn asks_about_private(state: &ProjectState, host: &str, private: &[IpAddr]) -> bool {
    !state.private_approved(host, private) && level(state).holds(rule::EGRESS_PRIVATE.risk)
}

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
        Request::Remote(op) => crate::remote::assess(action, op, level),
        Request::Tool { call, .. } => {
            let classification = from_rule(&tools::rule(state, action.agent, call, workspace));
            if matches!(
                call,
                x100_core::tool::ToolCall::EnvHttp(_) | x100_core::tool::ToolCall::RemoteRun(_)
            ) {
                Verdict::Ruled(Ruling::Hold(classification))
            } else {
                Verdict::Ruled(Ruling::new(level, classification))
            }
        }
        Request::Merge { task, .. } => {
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
            private,
            ..
        } => match egress::read(state, host, method, path, *git, private) {
            egress::Reading::Matched(m) => ruled(m),
            egress::Reading::Unknown { floor } => {
                classify::ask(action, Subject::Egress { host, method, path }, floor, level)
            }
        },
    }
}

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

fn merge_rule(state: &ProjectState, task: Option<TaskId>) -> Matched {
    let Some(task) = task else {
        return Matched::of(&rule::MERGE_BRANCH);
    };
    let delegator = state
        .task(task)
        .and_then(|t| t.state.assignment().map(|a| a.delegator));
    match delegator {
        Some(Party::Agent(_)) => Matched::of(&rule::MERGE_BRANCH),
        Some(Party::Builder) => Matched::of(&rule::MERGE_MAIN),
        None => Matched::because(&rule::MERGE_MAIN, "the task is not in the log"),
    }
}

fn merge_ruling(state: &ProjectState, mut rated: Classification) -> Ruling {
    let holds = state.project().is_none_or(|p| p.settings.merges_wait());
    if holds {
        rated.why = format!(
            "{} The project's setting has every landing on main wait for your review.",
            rated.why
        );
        Ruling::Hold(rated)
    } else {
        Ruling::Allow(rated)
    }
}
