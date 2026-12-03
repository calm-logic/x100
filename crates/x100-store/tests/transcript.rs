mod common;

use std::thread;

use x100_core::id::{AgentId, DriverId};
use x100_core::money::Usage;
use x100_core::time::Timestamp;
use x100_core::transcript::{Entry, Item, Pos, TurnEnd};
use x100_store::ProjectStore;

fn entry(driver: DriverId, i: u64, item: Item) -> Entry {
    Entry::new(Timestamp::from_millis(i), driver, item)
}

fn text(driver: DriverId, i: u64) -> Entry {
    entry(
        driver,
        i,
        Item::Text {
            text: format!("line {i}"),
        },
    )
}

#[test]
fn a_turn_across_two_drivers_reads_back_in_order_with_the_change_marked() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let (agent, other) = (AgentId::from_u128(1), AgentId::from_u128(2));
    let (first, second) = (DriverId::from_u128(1), DriverId::from_u128(2));
    let t = &store.transcripts;

    let script = [
        entry(first, 1, Item::DriverChanged { from: None }),
        entry(first, 2, Item::TurnStarted),
        entry(
            first,
            3,
            Item::Text {
                text: "reading".into(),
            },
        ),
        entry(
            first,
            4,
            Item::ToolCall {
                call: "c1".into(),
                name: "bash".into(),
                input: serde_json::json!({"command": "ls"}),
            },
        ),
        entry(
            first,
            5,
            Item::ToolResult {
                call: "c1".into(),
                output: "a\nb".into(),
                is_error: false,
            },
        ),
        entry(
            first,
            6,
            Item::Usage {
                usage: Usage {
                    input: 10,
                    output: 2,
                    ..Usage::default()
                },
            },
        ),
        entry(
            first,
            7,
            Item::TurnEnded {
                how: TurnEnd::Failed {
                    detail: "stream broke".into(),
                },
            },
        ),
        entry(second, 8, Item::DriverChanged { from: Some(first) }),
        entry(second, 9, Item::TurnStarted),
    ];
    for e in &script {
        t.append(agent, e.clone()).unwrap();
        // Another agent's entries do not disturb the numbering.
        t.append(other, text(first, 0)).unwrap();
    }

    let all = t.read(agent, None, 100).unwrap();
    assert_eq!(all.len(), script.len());
    for (i, ((pos, got), want)) in all.iter().zip(&script).enumerate() {
        assert_eq!(pos.0, i as u64 + 1);
        assert_eq!(got, want);
    }
    let tail = t.read(agent, Some(Pos(7)), 100).unwrap();
    assert_eq!(tail.len(), 2);
    assert_eq!(tail[0].1.item, Item::DriverChanged { from: Some(first) });
    assert_eq!(t.read(agent, Some(Pos(2)), 3).unwrap().len(), 3);
    assert_eq!(t.last(agent).unwrap(), Some(Pos(9)));
    assert_eq!(t.last(AgentId::from_u128(3)).unwrap(), None);
}

#[test]
fn positions_continue_after_the_store_is_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let agent = AgentId::from_u128(1);
    let d = DriverId::from_u128(1);
    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        store.transcripts.append(agent, text(d, 1)).unwrap();
        store.transcripts.append(agent, text(d, 2)).unwrap();
    }
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    assert_eq!(store.transcripts.append(agent, text(d, 3)).unwrap(), Pos(3));
}

#[test]
fn following_from_a_position_gets_the_stored_entries_then_new_ones_with_none_missed_or_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(1);
    let d = DriverId::from_u128(1);
    let t = store.transcripts.clone();
    for i in 1..=20 {
        t.append(agent, text(d, i)).unwrap();
    }
    let mut rx = t.follow(agent, Some(Pos(15))).unwrap();
    let writer = {
        let t = t.clone();
        thread::spawn(move || {
            for i in 21..=500 {
                t.append(agent, text(d, i)).unwrap();
            }
        })
    };
    writer.join().unwrap();
    let got: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|(p, _)| p.0)
        .collect();
    assert_eq!(got, (16..=500).collect::<Vec<_>>());
}

fn said(driver: DriverId, at: u64, turn: u32, task: u128, text: &str) -> Entry {
    let mut e = entry(driver, at, Item::Text { text: text.into() });
    e.turn = Some(turn);
    e.task = Some(x100_core::id::TaskId::from_u128(task));
    e
}

#[test]
fn two_drivers_of_one_agent_on_two_tasks_read_as_two_threads() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(1);
    let (a, b) = (DriverId::from_u128(1), DriverId::from_u128(2));
    let t = &store.transcripts;
    // The two drivers run at once, so their entries interleave in the agent's one numbering.
    for i in 1..=4u64 {
        t.append(agent, said(a, i, 1, 10, &format!("a{i}")))
            .unwrap();
        t.append(agent, said(b, i, 1, 20, &format!("b{i}")))
            .unwrap();
    }
    let texts = |rows: Vec<(Pos, Entry)>| -> Vec<String> {
        rows.into_iter()
            .map(|(_, e)| match e.item {
                Item::Text { text } => text,
                other => panic!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(
        texts(t.read_thread(agent, a, None, None, 100).unwrap()),
        ["a1", "a2", "a3", "a4"]
    );
    assert_eq!(
        texts(t.read_thread(agent, b, None, Some(Pos(4)), 2).unwrap()),
        ["b3", "b4"],
        "paged by position, within the thread"
    );
    let threads = t.threads(agent).unwrap();
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].driver, a);
    assert_eq!(threads[0].task, Some(x100_core::id::TaskId::from_u128(10)));
    assert_eq!(threads[1].task, Some(x100_core::id::TaskId::from_u128(20)));
    assert!(threads.iter().all(|s| s.entries == 4 && !s.historical));
}

#[test]
fn a_subagents_entries_are_its_own_thread_and_not_the_drivers() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let agent = AgentId::from_u128(1);
    let d = DriverId::from_u128(1);
    let t = &store.transcripts;
    t.append(agent, said(d, 1, 1, 10, "parent")).unwrap();
    for call in ["toolu_a", "toolu_b"] {
        let mut e = said(d, 2, 1, 10, &format!("child of {call}"));
        e.parent = Some(call.into());
        t.append(agent, e).unwrap();
    }
    let own = t.read_thread(agent, d, None, None, 10).unwrap();
    assert_eq!(own.len(), 1);
    let child = t.read_thread(agent, d, Some("toolu_b"), None, 10).unwrap();
    assert_eq!(child.len(), 1);
    assert!(matches!(&child[0].1.item, Item::Text { text } if text == "child of toolu_b"));
    assert_eq!(t.threads(agent).unwrap().len(), 3);
}

fn sourced(driver: DriverId, text: &str, source: &str) -> Entry {
    let mut e = entry(driver, 1, Item::Text { text: text.into() });
    e.source = Some(source.into());
    e
}

#[test]
fn a_source_is_stored_once_across_a_reopen_and_equal_text_from_two_sources_is_stored_twice() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let agent = AgentId::from_u128(1);
    let (d1, d2) = (DriverId::from_u128(1), DriverId::from_u128(2));
    let overlapping = |d| {
        vec![
            sourced(d, "same words", "claude:s:row1:0"),
            sourced(d, "same words", "claude:s:row2:0"),
            sourced(d, "other", "claude:s:row3:0"),
        ]
    };
    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        let t = &store.transcripts;
        let got: Vec<_> = overlapping(d1)
            .into_iter()
            .map(|e| t.admit(agent, e).unwrap())
            .collect();
        assert_eq!(got, [Some(Pos(1)), Some(Pos(2)), Some(Pos(3))]);
    }
    // A resumed provider session is read again from its start by the next driver of the agent,
    // and its first rows are the ones already stored.
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let t = &store.transcripts;
    let mut rx = t.follow(agent, Some(Pos(3))).unwrap();
    let mut replay = overlapping(d2);
    replay.push(sourced(d2, "new", "claude:s:row4:0"));
    let got: Vec<_> = replay
        .into_iter()
        .map(|e| t.admit(agent, e).unwrap())
        .collect();
    assert_eq!(got, [None, None, None, Some(Pos(4))]);
    assert_eq!(t.read(agent, None, 100).unwrap().len(), 4);
    // A follower hears of what was stored and of nothing that was left out.
    let (pos, e) = rx.try_recv().unwrap();
    assert_eq!(pos, Pos(4));
    assert!(matches!(e.item, Item::Text { text } if text == "new"));
    assert!(rx.try_recv().is_err());
    // `append` is for entries that are new, and says so when one is not.
    assert!(matches!(
        t.append(agent, sourced(d2, "again", "claude:s:row4:0")),
        Err(x100_store::Error::AlreadyStored(_))
    ));
    // A source is the agent's: another agent's entry of the same source is its own.
    let other = AgentId::from_u128(2);
    assert_eq!(
        t.admit(other, sourced(d2, "again", "claude:s:row4:0"))
            .unwrap(),
        Some(Pos(1))
    );
}

#[test]
fn entries_written_before_threads_were_kept_are_one_historical_thread_per_driver() {
    use rusqlite::Connection;
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let agent = AgentId::from_u128(1);
    let d = DriverId::from_u128(1);
    // The table as an earlier build made it, holding rows as it wrote them: no task, turn,
    // parent or source, and no index on any of them.
    let db = x100_store::database_path(dir.path());
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE transcript (agent TEXT NOT NULL, pos INTEGER NOT NULL, entry TEXT NOT NULL,
               PRIMARY KEY (agent, pos)) STRICT, WITHOUT ROWID;",
        )
        .unwrap();
        for (pos, text) in [(1, "first"), (2, "second")] {
            let row = format!(
                r#"{{"at":{pos},"driver":"{d}","item":{{"type":"text","text":"{text}"}}}}"#
            );
            conn.execute(
                "INSERT INTO transcript (agent, pos, entry) VALUES (?1, ?2, ?3)",
                rusqlite::params![agent.to_string(), pos, row],
            )
            .unwrap();
        }
    }
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let t = &store.transcripts;
    let rows = t.read_thread(agent, d, None, None, 10).unwrap();
    assert_eq!(rows.len(), 2);
    let threads = t.threads(agent).unwrap();
    assert_eq!(threads.len(), 1);
    assert!(threads[0].historical);
    assert_eq!(threads[0].task, None);
    // New entries join the same thread, and stop it being historical.
    t.append(agent, said(d, 3, 1, 10, "third")).unwrap();
    assert_eq!(t.read_thread(agent, d, None, None, 10).unwrap().len(), 3);
    assert!(!t.threads(agent).unwrap()[0].historical);
}

/// An entry says which event of the log it came after, and a reader of the log that reads
/// transcripts while it holds the log's lock does not stop the entries being stored: neither lock
/// is waited for while the other is held.
#[test]
fn an_entry_is_stored_after_the_logs_last_event_without_a_lock_held_against_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let (agent, d) = (AgentId::from_u128(1), DriverId::from_u128(1));
    let before = store.log.last();
    let pos = store.transcripts.append(agent, text(d, 1)).unwrap();
    let stored = store.transcripts.read(agent, None, 1).unwrap();
    assert_eq!(stored[0].0, pos);
    assert_eq!(
        stored[0].1.after, before,
        "it came after the log's last event"
    );

    let (done, finished) = std::sync::mpsc::channel();
    let (log, transcripts) = (store.log.clone(), store.transcripts.clone());
    let reader = thread::spawn({
        let done = done.clone();
        move || {
            for _ in 0..3000 {
                log.with_state(|_| transcripts.read(agent, None, 5).unwrap());
            }
            done.send(()).unwrap();
        }
    });
    let writer = thread::spawn({
        let transcripts = store.transcripts.clone();
        move || {
            for i in 2..3000 {
                transcripts.append(agent, text(d, i)).unwrap();
            }
            done.send(()).unwrap();
        }
    });
    for _ in 0..2 {
        finished
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the reader and the writer finish: neither waits on the other's lock");
    }
    reader.join().unwrap();
    writer.join().unwrap();
}
