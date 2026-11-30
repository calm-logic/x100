//! Check for a repaired local login without reading credentials or starting its program.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

use x100_core::event::DaemonEvent;
use x100_core::harness::Blocked;
use x100_core::party::Actor;
use x100_core::time::Timestamp;

use crate::{Orchestrator, blocking};

impl Orchestrator {
    /// Only allowed, installed logins that are awaiting repair need a filesystem check.
    pub async fn reassess_logins(&self) {
        let orch = self.clone();
        blocking(move || {
            let projects: Vec<_> = orch
                .projects
                .lock()
                .expect("projects lock")
                .values()
                .map(|p| p.ctx.clone())
                .collect();
            let mut allowed = BTreeSet::new();
            for ctx in projects {
                ctx.store.log.with_state(|s| {
                    if let Some(p) = s.project() {
                        allowed.extend(p.settings.allowed.iter().copied());
                    }
                });
            }
            let shared = &orch.shared;
            let blocked = shared.daemon.with_state(|d| {
                d.blocked()
                    .filter(|(id, b)| {
                        allowed.contains(id)
                            && matches!(b.why, Blocked::KeyRefused | Blocked::LoginNeeded)
                    })
                    .filter_map(|(id, b)| Some((id, *b, d.harness(id)?.login.clone()?)))
                    .collect::<Vec<_>>()
            });
            for (id, previous, login) in blocked {
                let Some(harness) = shared.harness(id) else {
                    continue;
                };
                if !modified_since(
                    Path::new(&login.0),
                    harness.login_files(),
                    previous.since,
                    shared.clock.now(),
                ) {
                    continue;
                }
                let _writer = shared.daemon_jobs.writer();
                if shared.daemon.with_state(|d| {
                    d.is_blocked(id) == Some(&previous)
                        && d.harness(id).and_then(|h| h.login.as_ref()) == Some(&login)
                }) {
                    match shared
                        .daemon
                        .append(Actor::Daemon, DaemonEvent::HarnessUnblocked { harness: id })
                    {
                        Ok(_) => shared.fleet.changed(),
                        Err(e) => eprintln!("x100: recording a repaired login failed: {e}"),
                    }
                }
            }
        })
        .await;
    }
}

fn modified_since(dir: &Path, files: &[&str], since: Timestamp, now: Timestamp) -> bool {
    files.iter().any(|name| {
        let Ok(meta) = dir.join(name).symlink_metadata() else {
            return false;
        };
        meta.is_file()
            && meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .is_some_and(|age| {
                    age.as_millis() > u128::from(since.as_millis())
                        && age.as_millis() <= u128::from(now.as_millis())
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use x100_core::time::{Clock, FakeClock};

    #[test]
    fn only_a_changed_login_file_on_the_refused_account_reopens_it() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let since = Timestamp::from_millis(10_000);
        let clock = FakeClock::new(since);
        let file = std::fs::File::create(first.path().join("login")).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(9))
            .unwrap();
        assert!(!modified_since(
            first.path(),
            &["login"],
            since,
            clock.now()
        ));
        clock.advance(Duration::from_secs(2));
        file.set_modified(UNIX_EPOCH + Duration::from_secs(11))
            .unwrap();
        assert!(modified_since(first.path(), &["login"], since, clock.now()));
        assert!(!modified_since(
            second.path(),
            &["login"],
            since,
            clock.now()
        ));
        assert!(!modified_since(
            first.path(),
            &["login"],
            clock.now(),
            clock.now()
        ));
    }
}
