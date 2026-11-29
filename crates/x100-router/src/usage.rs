//! Usage windows: what to record of a harness's report, what a limit message means, and the reset
//! that ends a window's hold on queued work.
//!
//! A report is recorded when it changes what is known (a window moved by a whole point, or its
//! reset time changed) or when the last record of a window is older than [`REHEAR`], so the log
//! says when each was last heard without a line for every turn. A window that holds anything back
//! (at or past the lowest share where work stops) gets a job at its reset, or, when its harness
//! gave no reset time, at the daemon's `limit_fallback` after it was heard, since nothing else
//! would clear it: the job records the reset, and the turn loops try their queued agents again. A
//! later report of the window replaces it either way.

use std::time::Duration;

use x100_core::capacity::{Account, UsageWindow};
use x100_core::event::DaemonEvent;
use x100_core::fold::DaemonState;
use x100_core::id::JobId;
use x100_core::job::{DaemonJob, Job, JobEvent, JobState, Schedule};
use x100_core::money::Percent;
use x100_core::party::Actor;
use x100_core::time::Timestamp;

/// How long an unchanged window goes before a report of it is recorded again.
pub const REHEAR: Duration = Duration::from_secs(10 * 60);

/// The daemon's events for a harness's report of `account`'s windows at `now`: the report, if it
/// says anything new, and a reset job for each window that now holds work back. `limit` is what
/// the harness said when a turn stopped on these windows. `new_job` names each job scheduled.
pub fn heard(
    daemon: &DaemonState,
    account: &Account,
    windows: Vec<UsageWindow>,
    limit: Option<String>,
    now: Timestamp,
    mut new_job: impl FnMut() -> JobId,
) -> Vec<(Actor, DaemonEvent)> {
    let known = daemon.windows(account);
    let news = limit.is_some()
        || windows.iter().any(|w| {
            known
                .iter()
                .find(|k| k.window.name == w.name)
                .is_none_or(|k| {
                    k.window.used != w.used
                        || k.window.resets_at != w.resets_at
                        || now.since(k.heard) >= REHEAR
                })
        });
    if !news {
        return Vec::new();
    }
    let settings = daemon.settings();
    let lowest = settings.new_work_below.min(settings.chief_and_leads_below);
    let mut out = Vec::new();
    for w in &windows {
        // A window with no reset time clears the daemon's fallback after it is heard.
        let at = w.resets_at.unwrap_or(now + settings.limit_fallback);
        if at <= now || w.used < lowest {
            continue;
        }
        let mut already = false;
        for (id, due) in resets(daemon, account, &w.name) {
            if due == at {
                already = true;
            } else {
                out.push(DaemonEvent::Job {
                    job: id,
                    event: JobEvent::Cancelled { by: Actor::Daemon },
                });
            }
        }
        if !already {
            out.push(DaemonEvent::JobScheduled(Job {
                id: new_job(),
                when: Schedule::Once { at },
                does: DaemonJob::ResetWindow {
                    account: account.clone(),
                    window: w.name.clone(),
                },
            }));
        }
    }
    out.insert(
        0,
        DaemonEvent::UsageReported {
            account: account.clone(),
            windows,
            limit,
        },
    );
    out.into_iter().map(|e| (Actor::Daemon, e)).collect()
}

/// The scheduled reset jobs of one window, with when each is due.
fn resets(daemon: &DaemonState, account: &Account, window: &str) -> Vec<(JobId, Timestamp)> {
    daemon
        .jobs()
        .filter_map(|j| match (&j.job.does, j.state) {
            (
                DaemonJob::ResetWindow {
                    account: a,
                    window: w,
                },
                JobState::Scheduled { due, .. },
            ) if a == account && w == window => Some((j.job.id, due)),
            _ => None,
        })
        .collect()
}

/// The window a turn stopped on, spent until it resets. `named` and `resets_at` are what could
/// be read from the harness's words or its structured report. When the words named no window,
/// the account's fullest window that resets later is taken to be it. When no reset time is known
/// either way, the login is taken to be spent for the daemon's `limit_fallback`, after which one
/// turn tries it again.
pub fn spent(
    daemon: &DaemonState,
    account: &Account,
    named: Option<String>,
    resets_at: Option<Timestamp>,
    now: Timestamp,
) -> UsageWindow {
    let resets_at = resets_at.filter(|at| *at > now);
    let fullest = daemon
        .windows(account)
        .iter()
        .filter(|k| k.window.resets_at.is_some_and(|at| at > now))
        .filter(|k| named.as_ref().is_none_or(|n| *n == k.window.name))
        .max_by_key(|k| k.window.used);
    let name = named
        .or_else(|| fullest.map(|k| k.window.name.clone()))
        .unwrap_or_else(|| "limit".into());
    let resets_at = resets_at
        .or_else(|| fullest.and_then(|k| k.window.resets_at))
        .unwrap_or(now + daemon.settings().limit_fallback);
    UsageWindow {
        name,
        used: Percent::ALL,
        resets_at: Some(resets_at),
        models: None,
    }
}

/// The event that records a window's reset when its job fires, if the window still resets then:
/// a later report may have moved its reset, and that report scheduled a job of its own.
pub fn window_reset(
    daemon: &DaemonState,
    job: &Job<DaemonJob>,
    now: Timestamp,
) -> Option<DaemonEvent> {
    let DaemonJob::ResetWindow { account, window } = &job.does else {
        return None;
    };
    daemon
        .windows(account)
        .iter()
        .find(|k| k.window.name == *window)
        .filter(|k| k.window.used > Percent::ZERO)
        .filter(|k| k.clears_at(daemon.settings().limit_fallback) <= now)
        .map(|_| DaemonEvent::WindowReset {
            account: account.clone(),
            window: window.clone(),
        })
}
