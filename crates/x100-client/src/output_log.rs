//! The words for an agent's drivers: what each was, why it started and why it ended. A thread
//! says these where its driver changes, and the Team view beside it.

use x100_core::driver::{Driver, DriverState, EndReason, StartReason};
use x100_core::fold::{DaemonState, ProjectState};

use crate::wording::{failure, planned, retired, stop_reason};
use crate::words;

/// "Claude Code · sonnet · Medium".
pub fn driver_label(daemon: &DaemonState, d: &Driver) -> String {
    format!(
        "{} · {} · {}",
        words::harness(daemon, d.harness),
        d.model.0,
        words::effort(d.effort)
    )
}

/// Why a driver ended, or `None` while it is live.
pub fn ended(state: &DriverState) -> Option<String> {
    Some(match state {
        DriverState::Ended(EndReason::Retired(r)) => format!("retired, {}", retired(*r)),
        DriverState::Ended(EndReason::HandedOff(p)) => format!("handed off, {}", planned(*p)),
        DriverState::Ended(EndReason::Stopped(s)) => format!("stopped, {}", stop_reason(*s)),
        DriverState::Failed(f) => format!("failed, {}", failure(f)),
        _ => return None,
    })
}

/// What a driver was started for.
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
