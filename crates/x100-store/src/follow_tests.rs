use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use x100_core::id::{AgentId, RunId};
use x100_core::run::Lease;
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey};
use x100_core::time::{FakeClock, Timestamp};

use crate::ProjectStore;
use crate::threads::upsert_in_tx;

fn open() -> (tempfile::TempDir, ProjectStore, ThreadKey) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(1_000)));
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let key = ThreadKey::run(AgentId::from_u128(1), RunId::from_u128(1));
    (dir, store, key)
}

fn said(key: &ThreadKey, id: &str, text: &str, streaming: bool) -> NewThreadItem {
    let mut item = NewThreadItem::for_run(
        key,
        Lease::first(key.run),
        key.run,
        id,
        Timestamp::from_millis(1_000),
        ItemBody::Text { text: text.into() },
    );
    item.streaming = streaming;
    item
}

fn heard(rx: &mut crate::FollowThreadItems) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    while let Ok(item) = rx.try_recv() {
        let ItemBody::Text { text } = item.body else {
            panic!("only text was written: {item:?}");
        };
        out.push((item.item_id, text, item.streaming));
    }
    out
}

fn row(id: &str, text: &str, streaming: bool) -> (String, String, bool) {
    (id.to_owned(), text.to_owned(), streaming)
}

#[test]
fn a_follower_reads_its_backlog_while_a_writer_holds_the_lock_and_misses_nothing_written_meanwhile()
{
    let (_dir, store, key) = open();
    let thread = key.to_string();
    store
        .threads
        .upsert(said(&key, "row-1", "first", false))
        .unwrap();
    store
        .threads
        .upsert(said(&key, "row-2", "Hel", true))
        .unwrap();

    let mut held = store.log.shared();
    let follower = {
        let threads = store.threads.clone();
        let thread = thread.clone();
        std::thread::spawn(move || threads.follow_thread(&thread, None).unwrap())
    };
    std::thread::sleep(Duration::from_millis(500));
    let mut next = HashMap::new();
    for item in [
        said(&key, "row-2", "Hello", false),
        said(&key, "row-3", "after", false),
    ] {
        upsert_in_tx(&held.conn, &held.next_pos, &mut next, item, None, &[]).unwrap();
    }
    held.next_pos.extend(next);
    drop(held);

    let mut rx = follower.join().unwrap();
    assert_eq!(
        heard(&mut rx),
        [
            row("row-1", "first", false),
            row("row-2", "Hel", true),
            row("row-2", "Hello", false),
            row("row-3", "after", false),
        ],
        "the backlog is read before the writer lets go, then what it wrote follows once"
    );

    store
        .threads
        .upsert(said(&key, "row-4", "live", false))
        .unwrap();
    store
        .threads
        .upsert(said(&key, "row-4", "live", false))
        .unwrap();
    assert_eq!(heard(&mut rx), [row("row-4", "live", false)]);
}

#[test]
fn a_write_finishes_while_a_follower_waits_to_read_its_backlog() {
    let (_dir, store, key) = open();
    let thread = key.to_string();
    store
        .threads
        .upsert(said(&key, "row-1", "first", false))
        .unwrap();

    let reading = store.log.reader();
    let follower = {
        let threads = store.threads.clone();
        std::thread::spawn(move || threads.follow_thread(&thread, None).unwrap())
    };
    std::thread::sleep(Duration::from_millis(200));
    let (done, finished) = mpsc::channel();
    let writer = {
        let threads = store.threads.clone();
        let item = said(&key, "row-2", "second", false);
        std::thread::spawn(move || {
            threads.upsert(item).unwrap();
            done.send(()).unwrap();
        })
    };
    finished
        .recv_timeout(Duration::from_secs(5))
        .expect("a write finishes while a follower waits to read its backlog");
    drop(reading);
    writer.join().unwrap();
    let mut rx = follower.join().unwrap();
    assert_eq!(
        heard(&mut rx),
        [row("row-1", "first", false), row("row-2", "second", false)]
    );
}
