//! The event log: replay, late subscribers, concurrent appends, corruption.

mod common;

use std::sync::Arc;
use std::thread;

use rusqlite::Connection;
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_core::testing::{daemon_log, fernleaf};
use x100_core::time::Timestamp;
use x100_store::{DaemonLog, Error, ProjectStore, database_path, open_daemon_log};

/// Appends runs of events with the same recorded time so each envelope keeps its time and
/// the fixture only commits once per clock tick.
fn replay<E: Clone + std::fmt::Debug + PartialEq, S>(
    log: &x100_store::EventLog<S>,
    clock: &x100_core::time::FakeClock,
    recorded: &[Envelope<E>],
) where
    S: x100_store::Folded<Event = E>,
{
    for batch in recorded.chunk_by(|a, b| a.at == b.at) {
        clock.set(batch[0].at).expect("the log only moves forward");
        let rows = batch.iter().map(|e| (e.by, e.event.clone())).collect();
        let got = log.append_all(rows).expect("valid events");
        assert_eq!(got.as_slice(), batch);
    }
}

#[test]
fn a_recorded_project_log_replays_to_identical_tab_state_after_reopening() {
    let recorded = fernleaf().log;
    assert!(recorded.len() > 600);
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        replay(&store.log, &fake, &recorded);
    }
    let reopened = ProjectStore::open(dir.path(), clock).unwrap();
    let expected = ProjectState::fold(&recorded).unwrap();
    assert_eq!(reopened.log.state(), expected);
    // Byte for byte, as a client would receive it.
    assert_eq!(
        serde_json::to_string(&reopened.log.state()).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    let all = reopened.log.read_after(None, usize::MAX >> 1).unwrap();
    assert_eq!(all, recorded);
}

#[test]
fn a_recorded_daemon_log_replays_to_identical_state() {
    let recorded = daemon_log(Timestamp::from_millis(1_000));
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    {
        let log = open_daemon_log(dir.path(), clock.clone()).unwrap();
        replay(&log, &fake, &recorded);
    }
    let reopened = open_daemon_log(dir.path(), clock).unwrap();
    assert_eq!(reopened.state(), DaemonState::fold(&recorded).unwrap());
}

#[test]
fn reading_pages_forward_and_newest_first() {
    let recorded = fernleaf().log;
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    replay(&store.log, &fake, &recorded[..50]);

    let first = store.log.read_after(None, 10).unwrap();
    assert_eq!(first, recorded[..10]);
    let next = store.log.read_after(Some(first[9].seq), 5).unwrap();
    assert_eq!(next, recorded[10..15]);

    let newest = store.log.read_before(None, 4).unwrap();
    let seqs: Vec<u64> = newest.iter().map(|e| e.seq.0).collect();
    assert_eq!(seqs, [50, 49, 48, 47]);
    let older = store.log.read_before(Some(Seq(47)), 3).unwrap();
    let seqs: Vec<u64> = older.iter().map(|e| e.seq.0).collect();
    assert_eq!(seqs, [46, 45, 44]);
    assert!(store.log.read_before(Some(Seq(1)), 10).unwrap().is_empty());
}

#[test]
fn an_event_the_fold_refuses_is_not_stored_and_the_log_carries_on() {
    let recorded = fernleaf().log;
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    replay(&store.log, &fake, &recorded[..20]);

    // A second Created is never valid.
    let again = recorded[0].event.clone();
    assert!(matches!(
        store.log.append(Actor::Builder, again),
        Err(Error::Rejected(_))
    ));
    assert_eq!(store.log.last(), Some(Seq(20)));
    assert_eq!(store.log.read_after(None, 100).unwrap().len(), 20);

    fake.set(recorded[20].at).unwrap();
    let e = store
        .log
        .append(recorded[20].by, recorded[20].event.clone())
        .unwrap();
    assert_eq!(e.seq, Seq(21));
    assert_eq!(
        store.log.state(),
        ProjectState::fold(&recorded[..21]).unwrap()
    );
}

#[test]
fn a_stored_event_the_fold_rejects_is_reported_as_corruption_with_its_number() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let recorded = fernleaf().log;
    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        replay(&store.log, &fake, &recorded[..5]);
    }
    // Written behind the store's back: a second creation of the project.
    let conn = Connection::open(database_path(dir.path())).unwrap();
    conn.execute(
        "INSERT INTO events (seq, at, by, event) VALUES (6, 1, ?1, ?2)",
        (
            serde_json::to_string(&Actor::Builder).unwrap(),
            serde_json::to_string(&recorded[0].event).unwrap(),
        ),
    )
    .unwrap();
    drop(conn);

    match ProjectStore::open(dir.path(), clock) {
        Err(Error::Corrupt(e)) => assert_eq!(e.seq, Seq(6)),
        other => panic!("expected corruption at 6, got {:?}", other.err()),
    }
}

#[test]
fn a_second_open_of_the_same_store_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let _first = ProjectStore::open(dir.path(), clock.clone()).unwrap();
    assert!(matches!(
        ProjectStore::open(dir.path(), clock),
        Err(Error::Locked(_))
    ));
}

fn setting(n: u32) -> DaemonEvent {
    DaemonEvent::SettingChanged(DaemonSetting::RetireAfterTasks(n))
}

#[test]
fn a_subscriber_that_connects_while_others_append_gets_a_snapshot_then_every_later_event_once() {
    const WRITERS: u32 = 4;
    const STEPS: u32 = 6;
    const EACH_STEP: u32 = 16;
    let step = Arc::new(std::sync::Barrier::new(WRITERS as usize + 1));
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let log: Arc<DaemonLog> = Arc::new(open_daemon_log(dir.path(), clock).unwrap());

    let writers: Vec<_> = (0..WRITERS)
        .map(|w| {
            let log = log.clone();
            let step = step.clone();
            thread::spawn(move || {
                for batch in 0..STEPS {
                    step.wait();
                    for i in batch * EACH_STEP..(batch + 1) * EACH_STEP {
                        log.append(Actor::Daemon, setting(w * 1000 + i)).unwrap();
                    }
                    step.wait();
                }
            })
        })
        .collect();

    // Race a new follower against each group of appends. The next group stays blocked
    // until the follower is subscribed, so the earlier followers always receive live events.
    let mut subscribers = Vec::new();
    for _ in 0..STEPS {
        step.wait();
        subscribers.push(log.snapshot_and_follow());
        step.wait();
    }
    for w in writers {
        w.join().unwrap();
    }
    let total = u64::from(WRITERS * STEPS * EACH_STEP);
    let everything = log.read_after(None, usize::MAX >> 1).unwrap();
    assert_eq!(everything.len() as u64, total);

    for (snapshot, mut rx) in subscribers {
        let at = snapshot.seq().map_or(0, |s| s.0);
        // The snapshot is exactly the fold of the log up to its sequence number.
        assert_eq!(
            snapshot,
            DaemonState::fold(&everything[..at as usize]).unwrap()
        );
        let mut got = Vec::new();
        while let Ok(e) = rx.try_recv() {
            got.push(e);
        }
        let seqs: Vec<u64> = got.iter().map(|e| e.seq.0).collect();
        let expected: Vec<u64> = (at + 1..=total).collect();
        assert_eq!(seqs, expected, "snapshot at {at}: a gap or a repeat");
        assert_eq!(got, everything[at as usize..]);
    }
}

#[test]
fn following_from_a_remembered_number_replays_what_was_missed_then_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let log = open_daemon_log(dir.path(), clock).unwrap();
    for i in 0..10 {
        log.append(Actor::Daemon, setting(i)).unwrap();
    }
    let mut rx = log.follow_after(Some(Seq(7))).unwrap();
    log.append(Actor::Daemon, setting(10)).unwrap();
    let seqs: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|e| e.seq.0)
        .collect();
    assert_eq!(seqs, [8, 9, 10, 11]);
}

#[test]
fn a_dropped_subscriber_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let log = open_daemon_log(dir.path(), clock).unwrap();
    let (_, rx) = log.snapshot_and_follow();
    drop(rx);
    log.append(Actor::Daemon, setting(1)).unwrap();
    log.append(Actor::Daemon, setting(2)).unwrap();
    assert_eq!(log.last(), Some(Seq(2)));
}

#[test]
fn project_events_carry_their_envelope_through_the_store_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let recorded = fernleaf().log;
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    replay(&store.log, &fake, &recorded[..3]);
    let e: Envelope<ProjectEvent> = store.log.read_after(Some(Seq(2)), 1).unwrap().remove(0);
    assert_eq!(e, recorded[2]);
}

fn preview(n: u32) -> ProjectEvent {
    ProjectEvent::PreviewSet {
        url: format!("http://preview/{n}"),
    }
}

#[test]
fn a_batch_with_a_refused_event_in_the_middle_writes_nothing_and_leaves_the_state_alone() {
    let recorded = fernleaf().log;
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    replay(&store.log, &fake, &recorded[..20]);
    let before = store.log.state();
    let (_, mut follower) = store.log.snapshot_and_follow();

    // A second Created is never valid, and the event before it was already applied to the state.
    let batch = vec![
        (Actor::Daemon, preview(1)),
        (Actor::Builder, recorded[0].event.clone()),
        (Actor::Daemon, preview(2)),
    ];
    assert!(matches!(
        store.log.append_all(batch),
        Err(Error::Rejected(_))
    ));
    assert_eq!(store.log.state(), before);
    assert_eq!(store.log.last(), Some(Seq(20)));
    assert_eq!(store.log.read_after(None, 100).unwrap().len(), 20);
    assert!(
        follower.try_recv().is_err(),
        "a follower saw a refused batch"
    );

    // The log carries on from the same number.
    let ok = store.log.append(Actor::Daemon, preview(3)).unwrap();
    assert_eq!(ok.seq, Seq(21));
}

#[test]
fn a_batch_gets_consecutive_numbers_and_survives_a_reopen() {
    let recorded = fernleaf().log;
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let state = {
        let store = ProjectStore::open(dir.path(), clock).unwrap();
        replay(&store.log, &fake, &recorded[..20]);
        let done = store
            .log
            .append_all((1..=3).map(|n| (Actor::Daemon, preview(n))).collect())
            .unwrap();
        let seqs: Vec<u64> = done.iter().map(|e| e.seq.0).collect();
        assert_eq!(seqs, [21, 22, 23]);
        assert!(store.log.append_all(Vec::new()).unwrap().is_empty());
        store.log.state()
    };
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    assert_eq!(store.log.last(), Some(Seq(23)));
    assert_eq!(store.log.state(), state);
}

#[test]
fn a_follower_sees_a_batch_whole_between_concurrent_single_appends() {
    const BATCHES: u32 = 16;
    const SIZE: u32 = 5;
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let log: Arc<DaemonLog> = Arc::new(open_daemon_log(dir.path(), clock).unwrap());
    let (_, mut rx) = log.snapshot_and_follow();

    let start = Arc::new(std::sync::Barrier::new(2));
    let single = {
        let log = log.clone();
        let start = start.clone();
        thread::spawn(move || {
            start.wait();
            for i in 0..BATCHES * SIZE {
                log.append(Actor::Daemon, setting(1_000_000 + i)).unwrap();
            }
        })
    };
    let batcher = {
        let log = log.clone();
        thread::spawn(move || {
            start.wait();
            for b in 0..BATCHES {
                let events = (0..SIZE).map(|i| (Actor::Daemon, setting(b * SIZE + i)));
                log.append_all(events.collect()).unwrap();
            }
        })
    };
    single.join().unwrap();
    batcher.join().unwrap();

    let mut got = Vec::new();
    while let Ok(e) = rx.try_recv() {
        got.push(e);
    }
    assert_eq!(got.len() as u32, 2 * BATCHES * SIZE);
    for (i, e) in got.iter().enumerate() {
        assert_eq!(e.seq.0, i as u64 + 1, "followers see events in order");
    }
    let value = |e: &Envelope<DaemonEvent>| match &e.event {
        DaemonEvent::SettingChanged(DaemonSetting::RetireAfterTasks(n)) => *n,
        other => panic!("unexpected {other:?}"),
    };
    // Each batch's values are consecutive and adjacent in what the follower received.
    let batched: Vec<u32> = got.iter().map(value).filter(|n| *n < 1_000_000).collect();
    assert_eq!(batched, (0..BATCHES * SIZE).collect::<Vec<_>>());
    let mut at = 0;
    while at < got.len() {
        let n = value(&got[at]);
        if n < 1_000_000 {
            assert_eq!(n % SIZE, 0, "a batch started mid-way");
            for k in 0..SIZE {
                assert_eq!(
                    value(&got[at + k as usize]),
                    n + k,
                    "another event inside a batch"
                );
            }
            at += SIZE as usize;
        } else {
            at += 1;
        }
    }
}

#[test]
fn matching_finds_events_by_the_words_in_them_newest_first_and_in_pages() {
    let recorded = fernleaf().log;
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    replay(&store.log, &fake, &recorded);

    // A word from a message in the log is found in that message, whatever the case.
    let body = recorded
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::MessageSent(m) if m.body.split_whitespace().count() > 3 => {
                Some(m.body.clone())
            }
            _ => None,
        })
        .expect("the scenario has a message");
    let word = body.split_whitespace().nth(1).unwrap();
    let hits = store
        .log
        .matching(&[&word.to_uppercase()], None, 1000)
        .unwrap();
    assert!(
        hits.iter()
            .any(|e| matches!(&e.event, ProjectEvent::MessageSent(m) if m.body == body))
    );
    // Newest first, and a page ends where the next begins.
    assert!(hits.windows(2).all(|w| w[0].seq > w[1].seq));
    let first = store.log.matching(&[word], None, 1).unwrap();
    let second = store.log.matching(&[word], Some(first[0].seq), 1).unwrap();
    assert_eq!(first[0].seq, hits.iter().map(|e| e.seq).max().unwrap());
    assert!(second[0].seq < first[0].seq);

    // Every term must be there, and nothing matches a word that is not.
    assert!(
        store
            .log
            .matching(&[word, "no-such-word-anywhere"], None, 10)
            .unwrap()
            .is_empty()
    );
    // LIKE's wildcards are text, not patterns.
    assert!(store.log.matching(&["%"], None, 10).unwrap().is_empty());
    assert!(store.log.matching(&["_"], None, 10).unwrap().len() < recorded.len());
}

/// A project log from a build before initialization: the project set up and a lead on its team,
/// with no `ProjectInitialized`, written behind the store's back as that build stored it.
#[test]
fn a_log_from_before_initialization_opens_with_its_team_and_takes_no_new_agent_until_initialized() {
    use x100_core::agent::Position;
    let recorded = fernleaf().log;
    let created = recorded[0].clone();
    let set_up = recorded
        .iter()
        .find(|e| matches!(e.event, ProjectEvent::SetUp(_)))
        .unwrap()
        .clone();
    let leads: Vec<_> = recorded
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::AgentAdded(a) if matches!(a.position, Position::Lead { .. }) => {
                Some((e.by, a.clone()))
            }
            _ => None,
        })
        .collect();
    let (by, first) = leads[0].clone();
    let (_, second) = leads[1].clone();

    let dir = tempfile::tempdir().unwrap();
    let (_fake, clock) = common::clock();
    drop(ProjectStore::open(dir.path(), clock.clone()).unwrap());
    let conn = Connection::open(database_path(dir.path())).unwrap();
    for (seq, by, event) in [
        (1, created.by, created.event),
        (2, set_up.by, set_up.event),
        (3, by, ProjectEvent::AgentAdded(first.clone())),
    ] {
        conn.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?1, ?2, ?3)",
            (
                seq,
                serde_json::to_string(&by).unwrap(),
                serde_json::to_string(&event).unwrap(),
            ),
        )
        .unwrap();
    }
    drop(conn);

    // It opens: the rule is not checked on replay, so its lead is still on the team.
    let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
    let state = store.log.state();
    let project = state.project().unwrap();
    assert!(project.team.members().any(|(m, _)| m == first.id));
    assert!(!project.is_initialized(), "it reads as not initialized");

    // A new agent is refused at append, and nothing is written.
    assert!(matches!(
        store.log.append(by, ProjectEvent::AgentAdded(second.clone())),
        Err(Error::Rejected(e)) if e.cause == x100_core::fold::Corrupt::NotInitialized
    ));
    assert_eq!(store.log.last(), Some(Seq(3)));

    // Once its chief initializes it, the team takes one.
    store
        .log
        .append_all(vec![
            (by, ProjectEvent::ProjectInitialized),
            (by, ProjectEvent::AgentAdded(second.clone())),
        ])
        .unwrap();
    drop(store);
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let state = store.log.state();
    let project = state.project().unwrap();
    assert!(project.is_initialized());
    assert!(project.team.members().any(|(m, _)| m == second.id));
}

/// A usage window that holds back only some models, as Antigravity's third-party quota records
/// it, reads back from the stored daemon log after a reopen with its models.
#[test]
fn a_window_over_some_models_reads_back_with_them_after_a_reopen() {
    use x100_core::capacity::{Account, UsageWindow};
    use x100_core::harness::{Login, ModelName};
    use x100_core::money::Percent;

    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let account = Account::Login(Login("/home/b/.gemini/antigravity-cli".into()));
    let window = UsageWindow {
        name: "third-party".into(),
        used: Percent::ALL,
        resets_at: Some(Timestamp::from_millis(455_386_000)),
        models: Some(
            ["claude-opus-5-5", "claude-sonnet-5-5"]
                .map(|m| ModelName(m.into()))
                .into(),
        ),
    };
    {
        let log = open_daemon_log(dir.path(), clock.clone()).unwrap();
        fake.set(Timestamp::from_millis(1_000)).unwrap();
        log.append(
            Actor::Daemon,
            DaemonEvent::UsageReported {
                account: account.clone(),
                windows: vec![window.clone()],
                limit: Some("\u{26a0} Third-party quota reached. Resets in 126h29m45s.".into()),
                backoff: None,
            },
        )
        .unwrap();
    }
    let reopened = open_daemon_log(dir.path(), clock).unwrap();
    let state = reopened.state();
    let windows = state.windows(&account);
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].window, window);
    assert!(
        windows[0]
            .window
            .covers(&ModelName("claude-opus-5-5".into()))
    );
    assert!(
        !windows[0]
            .window
            .covers(&ModelName("gemini-4-argon".into()))
    );
}

/// The owner asked whether a key's cool-off survives a daemon restart, as the hour's hold did: it
/// does, since the backoff is recorded with the limit in the daemon's log, and so is its reset
/// after a completed turn.
#[test]
fn a_keys_backoff_and_its_reset_read_back_after_a_reopen() {
    use std::time::Duration;
    use x100_core::capacity::{Account, Backoff, UsageWindow};
    use x100_core::id::HarnessId;
    use x100_core::money::Percent;

    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let account = Account::Harness(HarnessId::from_u128(2));
    let backoff = Backoff {
        count: 3,
        lasts: Duration::from_secs(8 * 60),
    };
    let held = |at: u64| DaemonEvent::UsageReported {
        account: account.clone(),
        windows: vec![UsageWindow {
            name: "limit".into(),
            used: Percent::ALL,
            resets_at: Some(Timestamp::from_millis(at)),
            models: None,
        }],
        limit: Some("Error 429, Status: RESOURCE_EXHAUSTED".into()),
        backoff: Some(backoff),
    };
    {
        let log = open_daemon_log(dir.path(), clock.clone()).unwrap();
        fake.set(Timestamp::from_millis(1_000)).unwrap();
        log.append(Actor::Daemon, held(481_000)).unwrap();
    }
    let reopened = open_daemon_log(dir.path(), clock.clone()).unwrap();
    assert_eq!(reopened.state().backoff(&account), Some(backoff));
    assert_eq!(
        reopened.state().windows(&account)[0].window.resets_at,
        Some(Timestamp::from_millis(481_000)),
        "the hold too"
    );
    reopened
        .append(
            Actor::Daemon,
            DaemonEvent::BackoffReset {
                account: account.clone(),
            },
        )
        .unwrap();
    drop(reopened);
    let again = open_daemon_log(dir.path(), clock).unwrap();
    assert_eq!(again.state().backoff(&account), None);
}
