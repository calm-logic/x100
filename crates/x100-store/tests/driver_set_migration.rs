//! The one-off migration `scripts/drop-driver-set.py` (tsk_01M8M0Q1VAPF87HY7S0CCTDPCT), on a copy
//! of a stored log with rows in the shape the build before PRD-83 (d918b63b^1) wrote for a driver
//! pin: an agent's `driver_set` events, a routine `set_driver` tool call with its action's events,
//! and an `agent_added` that carries a `driver` field. Today's build refuses the log before the
//! script, and opens it after with the same team, tasks and specs as before the pin. Every other
//! row is byte for byte as it was, a second run changes nothing, and a log a daemon holds is
//! refused, by its lock.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::{Connection, params};
use serde_json::Value;

/// A saved log from before task levels, retained for the migration tests.
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/migrate_task_levels/71379007-fernleaf"
);
const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/drop-driver-set.py"
);

type Row = (i64, i64, String, String);

fn rows(db: &Path) -> Vec<Row> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT seq, at, by, event FROM events ORDER BY seq")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn run(python: &Path, data: &Path) -> Output {
    Command::new(python)
        .arg("-I")
        .arg(SCRIPT)
        .arg(data)
        .output()
        .expect("the script runs")
}

fn said(o: &Output) -> String {
    format!(
        "exit {:?}\n{}{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// What the store folds for the data directory, less the log's length, which the pin's rows add to.
fn facts_but_length(data: &Path) -> Result<Value, String> {
    let mut facts = fixture::facts(data)?;
    for (_, p) in facts["projects"].as_object_mut().unwrap() {
        p.as_object_mut().unwrap().remove("events");
    }
    Ok(facts)
}

#[test]
fn the_migration_takes_the_driver_pin_out_and_the_log_opens_as_it_was() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    fixture::restore(Path::new(FIXTURE), data);
    // Bring the saved task rows to this build's shape before inserting the old driver-pin rows.
    let levels = Command::new(&python)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/migrate-task-levels.py"
        ))
        .arg(data)
        .output()
        .expect("the task-level migration runs");
    assert!(levels.status.success(), "{}", said(&levels));
    let before = facts_but_length(data).expect("today's build reads the fixture");
    let project: PathBuf = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .next()
        .expect("the fixture's project");
    let db = x100_store::database_path(&project);

    // The rows the build before PRD-83 wrote when the chief pinned itself with `set_driver`, then
    // the builder cleared the pin; and a lead added with a pin, as `form_team` wrote it then.
    let conn = Connection::open(&db).unwrap();
    let (last, at): (i64, i64) = conn
        .query_row(
            "SELECT seq, at FROM events ORDER BY seq DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let ceo = "agt_01M74XBRM0XXGXNJ95W4VTS9D4";
    let driver = "drv_01M74XBRM0YSZM5QDD5HK4TP9G";
    let act = "act_01M8M0Q1VAPF87HY7S0CCTD000";
    let pinned = r#"{"model":"claude-opus-5-5"}"#;
    let old: Vec<(String, String)> = vec![
        (
            format!(r#"{{"agent":"{ceo}"}}"#),
            format!(
                r#"{{"action_proposed":{{"id":"{act}","agent":"{ceo}","request":{{"tool":{{"driver":"{driver}","call":{{"set_driver":{{"agent":"{ceo}","driver":{pinned}}}}}}}}}}}}}"#
            ),
        ),
        (
            r#""daemon""#.into(),
            format!(
                r#"{{"action":{{"action":"{act}","event":{{"classified":{{"kind":"other","risk":"low","by":"rules","why":"Changes the project's own records and nothing outside it. [tool.routine]"}}}}}}}}"#
            ),
        ),
        (
            r#""daemon""#.into(),
            format!(r#"{{"action":{{"action":"{act}","event":"allowed"}}}}"#),
        ),
        (
            format!(r#"{{"agent":"{ceo}"}}"#),
            format!(r#"{{"agent":{{"agent":"{ceo}","event":{{"driver_set":{pinned}}}}}}}"#),
        ),
        (
            r#""daemon""#.into(),
            format!(r#"{{"action":{{"action":"{act}","event":"carried_out"}}}}"#),
        ),
        (
            r#""builder""#.into(),
            format!(r#"{{"agent":{{"agent":"{ceo}","event":{{"driver_set":null}}}}}}"#),
        ),
    ];
    for (i, (by, event)) in old.iter().enumerate() {
        conn.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
            params![last + 1 + i as i64, at, by, event],
        )
        .unwrap();
    }
    // The lead's `agent_added`, as it was written when a lead could be added pinned.
    let lead: String = conn
        .query_row(
            "SELECT event FROM events WHERE event LIKE '{\"agent_added\":%' ORDER BY seq LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let with_pin = lead.replacen(
        r#""agent_added":{"#,
        &format!(r#""agent_added":{{"driver":{pinned},"#),
        1,
    );
    assert_ne!(with_pin, lead);
    conn.execute(
        "UPDATE events SET event = ?1 WHERE event = ?2",
        params![with_pin, lead],
    )
    .unwrap();
    drop(conn);

    // Before the script, today's build refuses the log.
    let refused = fixture::facts(data).expect_err("today's build cannot read the pin");
    eprintln!("before the script: {refused}");
    assert!(
        refused.contains("set_driver") || refused.contains("driver_set"),
        "{refused}"
    );

    // A daemon holding the project's store, or its data directory, stops the script.
    let mine = rows(&db);
    {
        // The store's own open would refuse this log, so its lock is taken as the store takes it.
        let _held = held_as_the_store_holds_it(&project.join("store.lock"));
        let o = run(&python, data);
        assert_eq!(o.status.code(), Some(1), "{}", said(&o));
        assert!(said(&o).contains("store.lock is held"), "{}", said(&o));
    }
    {
        let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(
            x100_core::time::Timestamp::from_millis(0),
        ));
        let _daemon = x100_store::open_daemon_log(data, clock).expect("the daemon's log opens");
        let o = run(&python, data);
        assert_eq!(o.status.code(), Some(1), "{}", said(&o));
        assert!(said(&o).contains("daemon.lock is held"), "{}", said(&o));
    }
    assert_eq!(rows(&db), mine, "a refused run changes nothing");

    let o = run(&python, data);
    eprintln!("first run: {}", said(&o));
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(
        said(&o).contains("replaced 6 events (2 driver_set, 4 of set_driver actions)"),
        "{}",
        said(&o)
    );
    let after = rows(&db);
    assert_eq!(
        after.len(),
        mine.len(),
        "no row is dropped: the numbers stay"
    );
    let replaced: Vec<i64> = (last + 1..=last + 6).collect();
    for (was, now) in mine.iter().zip(&after) {
        if replaced.contains(&was.0) {
            assert_eq!(
                (was.0, was.1, &was.2),
                (now.0, now.1, &now.2),
                "same seq, time, actor"
            );
            let v: Value = serde_json::from_str(&now.3).unwrap();
            assert!(v["removed"]["what"].is_string(), "{}", now.3);
        } else {
            assert_eq!(was, now, "every other row is byte for byte as it was");
        }
    }
    assert!(project.join("store.sqlite.pre-driver-set").is_file());
    assert_eq!(
        rows(&project.join("store.sqlite.pre-driver-set")),
        mine,
        "the copy is the log as it was"
    );

    // Today's build opens it, with the team, tasks and specs as they were before the pin.
    let opened = facts_but_length(data).expect("today's build opens the migrated log");
    let mut diff = Vec::new();
    fixture::differences(&before, &opened, "", &mut diff);
    assert!(
        diff.is_empty(),
        "the state reads as before the pin: {diff:#?}"
    );

    let o = run(&python, data);
    eprintln!("second run: {}", said(&o));
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(said(&o).contains("nothing to replace"), "{}", said(&o));
    assert_eq!(rows(&db), after, "a second run changes nothing");
}

/// The lock a project's store takes on `path` (`db::Lock`), held as a daemon holds it.
fn held_as_the_store_holds_it(path: &Path) -> std::fs::File {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .unwrap();
    f.try_lock().expect("the lock is free");
    f
}
