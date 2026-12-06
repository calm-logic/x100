use x100_core::event::DaemonEvent;
use x100_core::fold::DaemonState;
use x100_core::harness::{CoolOff, HarnessModel, ProviderFailure};
use x100_core::id::JobId;
use x100_core::job::{DaemonJob, Job, JobEvent, JobState, Schedule};
use x100_core::party::Actor;
use x100_core::time::Timestamp;

pub fn cool_off(
    daemon: &DaemonState,
    of: HarnessModel,
    why: ProviderFailure,
    now: Timestamp,
    ends: JobId,
) -> Vec<(Actor, DaemonEvent)> {
    let mut lasts = daemon.settings().cool_off;
    if let ProviderFailure::RateLimited {
        retry_after: Some(after),
    } = &why
    {
        lasts = lasts.max(*after);
    }
    let until = now + lasts;
    let mut out = Vec::new();
    if let Some(old) = daemon.cooling_off(&of) {
        let scheduled = daemon
            .jobs()
            .any(|j| j.job.id == old.ends && matches!(j.state, JobState::Scheduled { .. }));
        if scheduled {
            out.push(DaemonEvent::Job {
                job: old.ends,
                event: JobEvent::Cancelled { by: Actor::Daemon },
            });
        }
    }
    out.push(DaemonEvent::CoolOffStarted {
        cool_off: CoolOff {
            of: of.clone(),
            why,
            until,
        },
        ends,
    });
    out.push(DaemonEvent::JobScheduled(Job {
        id: ends,
        when: Schedule::Once { at: until },
        does: DaemonJob::EndCoolOff(of),
    }));
    out.into_iter().map(|e| (Actor::Daemon, e)).collect()
}

pub fn cool_off_over(daemon: &DaemonState, job: &Job<DaemonJob>) -> Option<DaemonEvent> {
    let DaemonJob::EndCoolOff(of) = &job.does else {
        return None;
    };
    daemon
        .cooling_off(of)
        .filter(|c| c.ends == job.id)
        .map(|_| DaemonEvent::CoolOffEnded(of.clone()))
}
