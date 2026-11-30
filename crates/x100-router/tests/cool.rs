//! A cool-off lasts the daemon's set time, or longer if the provider asked, ends by its job, and a
//! second failure restarts it and calls the first end off.

mod common;

use std::time::Duration;

use common::*;
use x100_core::event::DaemonEvent;
use x100_core::harness::ProviderFailure;
use x100_core::id::JobId;
use x100_core::job::{DaemonJob, Job, JobEvent, Schedule};
use x100_core::testing::START;
use x100_router::{cool_off, cool_off_over};

fn fold(
    events: Vec<(x100_core::party::Actor, DaemonEvent)>,
    base: &[DaemonEvent],
) -> x100_core::fold::DaemonState {
    let mut all = base.to_vec();
    all.extend(events.into_iter().map(|(_, e)| e));
    fold_daemon(all)
}

fn base() -> Vec<DaemonEvent> {
    harnesses(true)
        .into_iter()
        .map(DaemonEvent::HarnessAdded)
        .collect()
}

#[test]
fn a_cool_off_lasts_the_set_time_or_what_the_provider_asked() {
    let d = fold_daemon(base());
    let first = cool_off(
        &d,
        small(),
        ProviderFailure::KeyRefused,
        START,
        JobId::from_u128(1),
    );
    let d = fold(first.clone(), &base());
    let record = d.cooling_off(&small()).expect("cooling off");
    assert_eq!(record.cool_off.until, START + Duration::from_secs(600));
    assert_eq!(record.ends, JobId::from_u128(1));

    let asked = ProviderFailure::RateLimited {
        retry_after: Some(Duration::from_secs(3600)),
    };
    let long = cool_off(
        &fold_daemon(base()),
        mid(),
        asked,
        START,
        JobId::from_u128(2),
    );
    let d = fold(long, &base());
    assert_eq!(
        d.cooling_off(&mid()).unwrap().cool_off.until,
        START + Duration::from_secs(3600)
    );
}

#[test]
fn a_second_failure_restarts_the_cool_off_and_only_the_latest_job_ends_it() {
    let mut log = base();
    let d = fold_daemon(log.clone());
    log.extend(
        cool_off(
            &d,
            small(),
            ProviderFailure::KeyRefused,
            START,
            JobId::from_u128(1),
        )
        .into_iter()
        .map(|(_, e)| e),
    );
    let d = fold_daemon(log.clone());
    let later = START + Duration::from_secs(60);
    let again = cool_off(
        &d,
        small(),
        ProviderFailure::KeyRefused,
        later,
        JobId::from_u128(2),
    );
    assert!(
        matches!(&again[0].1, DaemonEvent::Job { job, event: JobEvent::Cancelled { .. } } if *job == JobId::from_u128(1)),
        "{again:?}"
    );
    log.extend(again.into_iter().map(|(_, e)| e));
    let d = fold_daemon(log);
    let job = |id| Job {
        id: JobId::from_u128(id),
        when: Schedule::Once { at: later },
        does: DaemonJob::EndCoolOff(small()),
    };
    assert_eq!(cool_off_over(&d, &job(1)), None);
    assert_eq!(
        cool_off_over(&d, &job(2)),
        Some(DaemonEvent::CoolOffEnded(small()))
    );
}

#[test]
fn an_outage_expires_for_its_model_even_before_the_job_is_delivered() {
    use x100_router::availability;
    let events = cool_off(
        &fold_daemon(base()),
        small(),
        ProviderFailure::Outage {
            detail: "unreachable".into(),
        },
        START,
        JobId::from_u128(1),
    );
    let daemon = fold(events, &base());
    let installed = installed();
    let model = small().model;
    let current = availability(&daemon, &installed, CHEAP, &model, START);
    let cooldown = current.cooling.unwrap();
    assert!(matches!(&cooldown.why, ProviderFailure::Outage { .. }));
    assert!(
        availability(&daemon, &installed, CHEAP, &mid().model, START)
            .cooling
            .is_none()
    );
    assert!(
        availability(&daemon, &installed, CHEAP, &model, cooldown.until)
            .cooling
            .is_none()
    );
}

#[test]
fn replacing_one_bound_key_restores_only_its_account() {
    use x100_core::credential::{Credential, CredentialScope, Projects};
    use x100_core::harness::Blocked;
    use x100_core::id::CredentialRef;

    let mut events = Vec::new();
    let mut keys = Vec::new();
    for mut h in harnesses(true) {
        let key = CredentialRef::from_u128((keys.len() + 1) as u128);
        keys.push(key);
        h.credential = Some(key);
        events.push(DaemonEvent::CredentialAdded(Credential {
            reference: key,
            name: "test".into(),
            scope: CredentialScope {
                hosts: Default::default(),
                commands: Default::default(),
                projects: Projects::All,
            },
            vault: None,
        }));
        let id = h.id;
        events.push(DaemonEvent::HarnessAdded(h));
        events.push(DaemonEvent::HarnessBlocked {
            harness: id,
            why: Blocked::KeyRefused,
        });
    }
    let before = fold_daemon(events.clone());
    assert!(before.is_blocked(CHEAP).is_some());
    assert!(before.is_blocked(DEAR).is_some());
    events.push(DaemonEvent::CredentialReplaced {
        credential: keys[0],
    });
    let repaired = fold_daemon(events);
    assert!(repaired.is_blocked(CHEAP).is_none());
    assert!(repaired.is_blocked(DEAR).is_some());
}
