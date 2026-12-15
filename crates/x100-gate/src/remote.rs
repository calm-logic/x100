use x100_core::action::{Action, ActionKind, AskMeAbout, Classification, Risk};
use x100_core::environment::EnvironmentPurpose;
use x100_core::environment::remote::RemoteOperation;

use crate::classify::{self, Subject};
use crate::command::{self, Reading};
use crate::gate::{Ruling, Verdict, from_rule};
use crate::rule::{self, Matched};

pub(crate) fn always_held(op: &RemoteOperation) -> bool {
    op.purpose == EnvironmentPurpose::Production
}

pub(crate) fn assess(action: &Action, op: &RemoteOperation, level: AskMeAbout) -> Verdict {
    let place = place(op);
    let rated = match command::read(&op.command, None) {
        Reading::Matched(m) => higher(from_rule(&m), place),
        Reading::Unknown if place.risk < Risk::High => {
            return match classify::ask(action, Subject::Command(&op.command), place.risk, level) {
                Verdict::Ruled(ruling) => {
                    let rated = higher(ruling.classification().clone(), place);
                    Verdict::Ruled(Ruling::new(level, rated))
                }
                asking => asking,
            };
        }
        Reading::Unknown | Reading::Ordinary => place,
    };
    Verdict::Ruled(if always_held(op) {
        Ruling::Hold(rated)
    } else {
        Ruling::new(level, rated)
    })
}

fn place(op: &RemoteOperation) -> Classification {
    let row = match op.purpose {
        EnvironmentPurpose::Production => &rule::REMOTE_PRODUCTION,
        EnvironmentPurpose::Staging => &rule::REMOTE_STAGING,
        EnvironmentPurpose::Compute
        | EnvironmentPurpose::Preview
        | EnvironmentPurpose::Development => &rule::REMOTE_RUN,
    };
    let mut rated = from_rule(&Matched::because(row, op.machine_name.clone()));
    if op.risk_floor > rated.risk {
        rated.risk = op.risk_floor;
        rated.why.push_str(&format!(
            " You set every command on {} to at least {:?} risk.",
            op.machine_name, op.risk_floor
        ));
    }
    rated
}

fn higher(command: Classification, place: Classification) -> Classification {
    Classification {
        kind: match place.kind {
            ActionKind::Other => command.kind,
            kind => kind,
        },
        risk: command.risk.max(place.risk),
        by: command.by,
        why: format!("{} {}", command.why, place.why),
    }
}
