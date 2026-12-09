use x100_core::fold::{DaemonState, ProjectState};
use x100_core::run::{EndReason, LeaseGrant, LeaseStart, LeaseState};

use crate::wording::{failure, planned, retired, stop_reason};
use crate::words;

pub fn lease_label(daemon: &DaemonState, d: &LeaseGrant) -> String {
    format!(
        "{} · {} · {}",
        words::harness(daemon, d.harness),
        d.model.0,
        words::effort(d.effort)
    )
}

pub fn ended(state: &LeaseState) -> Option<String> {
    Some(match state {
        LeaseState::Ended(EndReason::Retired(r)) => format!("retired, {}", retired(*r)),
        LeaseState::Ended(EndReason::HandedOff(p)) => format!("handed off, {}", planned(*p)),
        LeaseState::Ended(EndReason::Stopped(s)) => format!("stopped, {}", stop_reason(*s)),
        LeaseState::Ended(EndReason::Rewound) => {
            "rewound, the daemon restarted before it took its prompt".into()
        }
        LeaseState::Failed(f) => format!("failed, {}", failure(f)),
        _ => return None,
    })
}

pub fn started_for(p: &ProjectState, why: &LeaseStart) -> String {
    match why {
        LeaseStart::NewTask { task } => match p.task(*task) {
            Some(t) => format!("for the task “{}”", t.task.title),
            None => "for a new task".into(),
        },
        LeaseStart::Wake => "woken by its inbox".into(),
        LeaseStart::Handoff(_) => "to carry on the work".into(),
        LeaseStart::Resumed { .. } => "resuming its prior session".into(),
        LeaseStart::Continued { from, .. } => format!("continuing run {from} in a fresh session"),
    }
}
