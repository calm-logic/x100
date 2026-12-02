//! The one-off migration `scripts/migrate-inbox-waits.py`, on copies of stored logs that hold waits
//! in the shape this build removed: a wait naming what it waited for (`on`), and a wait that ended
//! `satisfied` or `cannot_happen`. The inputs are the `approved`, `check-every`, `fernleaf` and
//! `review` scenarios as main's build 0e06b00e wrote them, the last before this change, which
//! between them wait on a job, a report, a reply, a decision and a merge.
//!
//! Today's build refuses each log before the script. After it, every wait reads in the new shape,
//! with its row's sequence number, time and actor as they were; every other row is byte for byte
//! as it was; each log folds to what the build that wrote it folded, but for the flag the fold no
//! longer keeps; and a second run changes nothing. A log a daemon holds is refused, by its lock,
//! and changes nothing.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::Connection;
use serde_json::Value;
use x100_core::event::ProjectEvent;

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/migrate-inbox-waits.py"
);
/// The logs as build 0e06b00e wrote them, kept as this migration's input: the stored-log fixtures
/// hold only logs today's build can read.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/inbox_waits_migration");
const SCENARIOS: [&str; 4] = ["approved", "check-every", "fernleaf", "review"];
/// As `stored_logs.rs` has them: defaults the owner changed, which a log from before that never set
/// them reads as the new value.
const CHANGED_DEFAULTS: &[(&str, u64, u64)] = &[
    ("/daemon/settings/retire_at_context", 70, 50),
    ("/daemon/settings/compact_at_context", 50, 40),
];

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

/// The one project of a data directory the fixture restored.
fn project_db(data: &Path) -> PathBuf {
    let dir = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .next()
        .expect("the fixture has a project");
    dir.join("store.sqlite")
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

/// A data directory with `scenario` restored in it, and the directory that holds it.
fn restored(scenario: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(&Path::new(FIXTURES).join(scenario), &data);
    (dir, data)
}

/// What a stored event holds in the old shape: the kinds of target its waits named, and the ends
/// that are gone.
fn old_shapes(event: &str, out: &mut Vec<String>) {
    let v: Value = serde_json::from_str(event).unwrap();
    walk(&v, &mut |key, value| match key {
        "wait_opened" => {
            if let Some(on) = value.get("on").and_then(Value::as_object) {
                out.extend(on.keys().map(|k| format!("on {k}")));
            }
        }
        "wait_ended" => {
            if let Some(end) = value
                .get("end")
                .and_then(Value::as_str)
                .filter(|e| ["satisfied", "cannot_happen"].contains(e))
            {
                out.push(format!("end {end}"));
            }
        }
        "call" if value.get("wait").and_then(|w| w.get("on")).is_some() => {
            out.push("call on".into());
        }
        _ => {}
    });
}

fn walk(v: &Value, f: &mut impl FnMut(&str, &Value)) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                f(k, x);
                walk(x, f);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, f)),
        _ => {}
    }
}

/// `v` with every key named `key` taken out, at any depth.
fn without(v: &mut Value, key: &str) {
    match v {
        Value::Object(m) => {
            m.remove(key);
            m.values_mut().for_each(|x| without(x, key));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| without(x, key)),
        _ => {}
    }
}

#[test]
fn every_wait_takes_the_new_shape_and_each_log_folds_as_its_build_folded() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let mut kinds = Vec::new();
    for scenario in SCENARIOS {
        let (_dir, data) = restored(scenario);
        let db = project_db(&data);
        let before = rows(&db);
        let mut shapes = Vec::new();
        for r in &before {
            old_shapes(&r.3, &mut shapes);
        }
        assert!(
            !shapes.is_empty(),
            "{scenario} holds waits in the old shape"
        );
        kinds.extend(shapes);

        let refused = fixture::facts(&data);
        assert!(
            refused.is_err(),
            "{scenario}: today's build refuses a log with waits in the old shape"
        );

        let first = run(&python, &data);
        assert_eq!(first.status.code(), Some(0), "{}", said(&first));
        let after = rows(&db);
        assert_eq!(
            after.len(),
            before.len(),
            "{scenario}: no row is added or removed"
        );
        for (b, a) in before.iter().zip(&after) {
            assert_eq!(
                (b.0, b.1, &b.2),
                (a.0, a.1, &a.2),
                "{scenario}: sequence, time and actor stay"
            );
            let mut was = Vec::new();
            old_shapes(&b.3, &mut was);
            let mut now = Vec::new();
            old_shapes(&a.3, &mut now);
            assert!(
                now.is_empty(),
                "{scenario}: event {} still has {now:?}",
                a.0
            );
            if was.is_empty() {
                assert_eq!(
                    a.3, b.3,
                    "{scenario}: event {} is byte for byte as it was",
                    b.0
                );
                continue;
            }
            // The row reads in today's type and writes back the same: nothing in it is dropped.
            let stored: Value = serde_json::from_str(&a.3).unwrap();
            let read: ProjectEvent = serde_json::from_str(&a.3)
                .unwrap_or_else(|e| panic!("{scenario}: event {} reads today: {e}", a.0));
            assert_eq!(
                serde_json::to_value(&read).unwrap(),
                stored,
                "{scenario}: event {} reads whole",
                a.0
            );
        }

        let found = fixture::facts(&data)
            .unwrap_or_else(|e| panic!("{scenario}: the migrated log reads: {e}"));
        let mut stored: Value = serde_json::from_str(
            &std::fs::read_to_string(Path::new(FIXTURES).join(scenario).join(fixture::FACTS))
                .unwrap(),
        )
        .unwrap();
        // The fold no longer marks a message whose reply was waited on: no wait names one.
        without(&mut stored, "awaited");
        for (at, old, new) in CHANGED_DEFAULTS {
            if let Some(v) = stored.pointer_mut(at)
                && v.as_u64() == Some(*old)
            {
                *v = (*new).into();
            }
        }
        let mut diff = Vec::new();
        fixture::differences(&stored, &found, "", &mut diff);
        assert!(diff.is_empty(), "{scenario} folds as it did: {diff:#?}");

        let backup = db.with_file_name("store.sqlite.pre-inbox-waits");
        assert_eq!(
            rows(&backup),
            before,
            "{scenario}: the copy keeps the log as it was"
        );

        let second = run(&python, &data);
        assert_eq!(second.status.code(), Some(0), "{}", said(&second));
        assert_eq!(rows(&db), after, "{scenario}: a second run changes no row");
        assert!(
            String::from_utf8_lossy(&second.stdout).contains("no wait in the old shape"),
            "{}",
            said(&second)
        );
    }
    for kind in [
        "on job",
        "on report",
        "on reply",
        "on decision",
        "on merge",
        "call on",
        "end satisfied",
    ] {
        assert!(
            kinds.iter().any(|k| k == kind),
            "the inputs hold a wait with {kind}: {kinds:?}"
        );
    }
}

/// None of the old build's runs ended a wait any other way than satisfied, so the other two ends
/// it stored are written into a copy by hand: one that could no longer happen becomes `arrived`,
/// since what ended it reached the inbox, and one that ran out stays `expired`. The rows are
/// rewritten in place, as an end and as an inbox item.
#[test]
fn a_wait_that_could_no_longer_happen_arrived_and_one_that_ran_out_stays_expired() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let (_dir, data) = restored("fernleaf");
    let db = project_db(&data);
    let ended: Vec<i64> = rows(&db)
        .iter()
        .filter(|r| r.3.contains("\"wait_ended\":{\"wait\""))
        .map(|r| r.0)
        .collect();
    assert!(ended.len() >= 2, "fernleaf ends at least two waits");
    let conn = Connection::open(&db).unwrap();
    let set = |seq: i64, end: &str| {
        conn.execute(
            "UPDATE events SET event = replace(event, '\"end\":\"satisfied\"', ?1) WHERE seq = ?2",
            (format!("\"end\":\"{end}\""), seq),
        )
        .unwrap();
    };
    set(ended[0], "cannot_happen");
    set(ended[1], "expired");
    drop(conn);

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let after = rows(&db);
    let event = |seq: i64| after.iter().find(|r| r.0 == seq).unwrap().3.clone();
    assert!(
        event(ended[0]).contains("\"end\":\"arrived\""),
        "{}",
        event(ended[0])
    );
    assert!(
        event(ended[1]).contains("\"end\":\"expired\""),
        "{}",
        event(ended[1])
    );
    assert!(
        fixture::facts(&data).is_ok(),
        "the log reads after the migration"
    );
}

#[test]
fn a_daemon_holding_the_data_directory_refuses_the_migration_and_nothing_changes() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let (_dir, data) = restored("fernleaf");
    let db = project_db(&data);
    let before = rows(&db);

    // The daemon holds its lock on the data directory while the script runs.
    let held = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data.join("daemon.lock"))
        .unwrap();
    held.try_lock().expect("the test takes the daemon's lock");

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is held"),
        "{}",
        said(&out)
    );
    assert_eq!(rows(&db), before, "a refused run changes nothing");
    assert!(!db.with_file_name("store.sqlite.pre-inbox-waits").exists());
}
