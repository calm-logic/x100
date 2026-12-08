use x100_core::fold::{DaemonState, ProjectState};
use x100_core::run::{Driver, EndReason, LeaseState, StartReason};

use crate::wording::{failure, planned, retired, stop_reason};
use crate::words;

pub fn lease_label(daemon: &DaemonState, d: &Driver) -> String {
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
        LeaseState::Failed(f) => format!("failed, {}", failure(f)),
        _ => return None,
    })
}

pub fn started_for(p: &ProjectState, why: &StartReason) -> String {
    match why {
        StartReason::NewTask { task } => match p.task(*task) {
            Some(t) => format!("for the task “{}”", t.task.title),
            None => "for a new task".into(),
        },
        StartReason::Wake => "woken by its inbox".into(),
        StartReason::Handoff(_) => "to carry on the work".into(),
        StartReason::Resumed { .. } => "resuming its prior session".into(),
    }
}
