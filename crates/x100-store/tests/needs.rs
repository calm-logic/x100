mod common;

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Key, Waiting, WaitingKind};
use x100_core::harness::Blocked;
use x100_core::id::HarnessId;
use x100_core::need::{How, Need};
use x100_core::party::Actor;
use x100_core::testing::fernleaf;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_core::time::{FakeClock, Timestamp};
use x100_store::ProjectStore;

fn replay(store: &ProjectStore, clock: &FakeClock, recorded: &[Envelope<ProjectEvent>]) {
    for batch in recorded.chunk_by(|a, b| a.at == b.at) {
        clock.set(batch[0].at).expect("the log only moves forward");
        let rows = batch.iter().map(|e| (e.by, e.event.clone())).collect();
        store.log.append_all(rows).expect("valid events");
    }
}

fn cards(store: &ProjectStore) -> Vec<(ThreadItem, Need)> {
    store
        .threads
        .read_thread_kind("lead", "need")
        .expect("the lead thread")
        .into_iter()
        .map(|row| match &row.body {
            ItemBody::Need { need } => {
                let need = need.clone();
                (row, need)
            }
            other => panic!("a need row holds a need: {other:?}"),
        })
        .collect()
}

fn of(store: &ProjectStore, key: Key) -> Vec<(ThreadItem, Need)> {
    let mut rows = cards(store);
    rows.retain(|(_, need)| need.key() == key);
    rows
}

#[test]
fn a_reopened_log_keeps_its_open_cards_and_numbers_new_ones_after_them() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, clock) = common::clock();
    let harness = HarnessId::from_u128(9);
    let blocked = Waiting {
        kind: WaitingKind::Harness {
            harness,
            why: Blocked::KeyRefused,
            occurrence: Seq(1),
        },
        since: Timestamp::from_millis(5_000),
    };
    let before = {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        replay(&store, &fake, &fernleaf().log);
        store.log.set_outside_needs(vec![blocked.clone()]).unwrap();
        cards(&store)
    };
    let first = before.len();
    let (opened, _) = before.last().cloned().expect("the harness card");
    assert_eq!(opened.item_id, format!("need:{}", first - 1));

    let store = ProjectStore::open(dir.path(), clock).unwrap();
    assert_eq!(cards(&store), before, "opening writes nothing");
    store
        .log
        .append(Actor::Builder, ProjectEvent::Paused)
        .unwrap();
    let held = of(&store, Key::Harness(harness));
    assert_eq!(held.len(), 1, "{held:#?}");
    assert_eq!(held[0].0, opened, "the harness card is untouched");
    let paused = of(&store, Key::Paused);
    assert_eq!(paused.len(), 1, "{paused:#?}");
    assert_eq!(paused[0].0.item_id, format!("need:{first}"), "ids continue");
    assert!(paused[0].1.is_open());

    store.log.set_outside_needs(Vec::new()).unwrap();
    let held = of(&store, Key::Harness(harness));
    assert_eq!(held.len(), 1, "{held:#?}");
    assert_eq!(held[0].0.position, opened.position, "settled in place");
    let settled = held[0].1.settled.expect("settled");
    assert_eq!((settled.by, settled.how), (Actor::Daemon, How::Cleared));
}
