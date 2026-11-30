//! The one-off migration `scripts/migrate-planned-tasks.py`, on a copy of a stored log that holds
//! `list_planned_tasks` calls, the tool this build removed. The input is the `discard` scenario
//! of build 1262d02a, whose chief lists the planned tasks, then discards one, then lists again.
//!
//! Today's build refuses the log before the script: the call no longer parses. After it, every
//! such call is the `search_tasks` the tool always meant (the planned tasks), with its row's
//! sequence number, time, actor and action id as they were; every other row is byte for byte as
//! it was, the log folds with the same tasks, and a second run changes nothing. A log a daemon
//! holds is refused, by its lock, and changes nothing.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::Connection;
use serde_json::Value;
use x100_core::fold::TaskRecord;
use x100_core::task_search::TaskStatus;
use x100_core::tool::ToolCall;

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/migrate-planned-tasks.py"
);
/// The `discard` log as build 1262d02a wrote it, kept as this migration's input: the stored-log
/// fixtures hold only logs today's build can read.
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/planned_tasks_migration/discard"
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

/// The one project of a data directory the fixture restored.
fn project_db(data: &Path) -> PathBuf {
    let projects = data.join("projects");
    let dir = std::fs::read_dir(&projects)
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

/// The call an `action_proposed` event carries, if it is one.
fn proposed_call(event: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(event).ok()?;
    let proposed = v.get("action_proposed")?;
    Some(proposed["request"]["tool"]["call"].clone())
}

/// The tasks a build folds from a data directory, as the log's own records, in opening order.
fn tasks(data: &Path) -> Vec<TaskRecord> {
    fixture::states(data)
        .into_iter()
        .flat_map(|s| s.opened_tasks().into_iter().cloned().collect::<Vec<_>>())
        .collect()
}

#[test]
fn the_migration_rewrites_the_listing_calls_and_the_log_folds_as_it_did() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FIXTURE), &data);
    let db = project_db(&data);
    let before = rows(&db);
    let listing: Vec<_> = before
        .iter()
        .filter(|r| proposed_call(&r.3).is_some_and(|c| c.get("list_planned_tasks").is_some()))
        .map(|r| r.0)
        .collect();
    assert!(
        !listing.is_empty(),
        "the fixture holds list_planned_tasks calls"
    );

    // Before the script, this build cannot read the log: the call is no longer a tool.
    let refused = fixture::facts(&data);
    assert!(
        refused.is_err(),
        "today's build refuses a log that holds list_planned_tasks: {refused:?}"
    );

    let first = run(&python, &data);
    assert_eq!(first.status.code(), Some(0), "{}", said(&first));
    let after = rows(&db);

    assert_eq!(after.len(), before.len(), "no row is added or removed");
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(
            (b.0, b.1, &b.2),
            (a.0, a.1, &a.2),
            "sequence, time and actor stay"
        );
        if listing.contains(&b.0) {
            let call = proposed_call(&a.3).expect("the rewritten row is an action_proposed");
            assert_eq!(
                call,
                serde_json::json!({ "search_tasks": { "status": ["new_idea"] } }),
                "event {} is the planned-task search",
                b.0
            );
            let parsed: ToolCall = serde_json::from_value(call).expect("the call parses today");
            match parsed {
                ToolCall::SearchTasks { filter } => {
                    assert_eq!(filter.status, vec![TaskStatus::NewIdea]);
                }
                other => panic!("event {} parsed as {other:?}", b.0),
            }
            let mut old: Value = serde_json::from_str(&b.3).unwrap();
            let mut new: Value = serde_json::from_str(&a.3).unwrap();
            old["action_proposed"]["request"]["tool"]["call"] = Value::Null;
            new["action_proposed"]["request"]["tool"]["call"] = Value::Null;
            assert_eq!(old, new, "only the call changes in event {}", b.0);
        } else {
            assert_eq!(a.3, b.3, "event {} is byte for byte as it was", b.0);
        }
    }

    let folded = tasks(&data);
    assert!(!folded.is_empty(), "the migrated log folds with its tasks");

    let backup = db.with_file_name("store.sqlite.pre-planned-tasks");
    assert_eq!(rows(&backup), before, "the copy keeps the log as it was");

    let second = run(&python, &data);
    assert_eq!(second.status.code(), Some(0), "{}", said(&second));
    assert_eq!(rows(&db), after, "a second run changes no row");
    assert!(
        String::from_utf8_lossy(&second.stdout).contains("no list_planned_tasks call"),
        "{}",
        said(&second)
    );
}

#[test]
fn a_daemon_holding_the_data_directory_refuses_the_migration_and_nothing_changes() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FIXTURE), &data);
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
    assert!(!db.with_file_name("store.sqlite.pre-planned-tasks").exists());
}

/// A copy an interrupted run left behind, whole or part: a zero-byte file, and the first bytes of
/// a real copy. The script must not take either for the copy. It copies again, from the log, which
/// it has not yet changed, and only then rewrites the log (T-185, the retry hole).
#[test]
fn an_incomplete_copy_left_by_an_interrupted_run_is_replaced_before_the_log_changes() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    for (name, partial) in [("zero-byte", false), ("truncated", true)] {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("x100");
        std::fs::create_dir_all(&data).unwrap();
        fixture::restore(Path::new(FIXTURE), &data);
        let db = project_db(&data);
        let before = rows(&db);
        let backup = db.with_file_name("store.sqlite.pre-planned-tasks");
        if partial {
            let whole = std::fs::read(&db).unwrap();
            std::fs::write(&backup, &whole[..whole.len().min(100)]).unwrap();
        } else {
            std::fs::write(&backup, b"").unwrap();
        }

        let out = run(&python, &data);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", said(&out));
        assert_eq!(
            rows(&backup),
            before,
            "{name}: the copy is complete and keeps the log as it was"
        );
        assert!(
            !db.with_file_name("store.sqlite.pre-planned-tasks.tmp")
                .exists(),
            "{name}: no temporary copy is left behind"
        );
        assert!(
            rows(&db)
                .iter()
                .any(|r| r.3.contains("search_tasks") && !r.3.contains("list_planned_tasks")),
            "{name}: the log was migrated after the copy was complete"
        );
    }
}

/// A valid copy of another log with the same number of rows must not be kept as this log's copy:
/// the script refuses, and neither the log nor the copy changes (T-185, the same-count case).
#[test]
fn a_copy_with_the_same_number_of_rows_that_is_not_this_log_is_refused_and_nothing_changes() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FIXTURE), &data);
    let db = project_db(&data);
    let before = rows(&db);
    let backup = db.with_file_name("store.sqlite.pre-planned-tasks");
    std::fs::copy(&db, &backup).unwrap();
    {
        // The same count, and one row of another log.
        let conn = Connection::open(&backup).unwrap();
        let seq = before[before.len() / 2].0;
        conn.execute(
            "UPDATE events SET event = '{\"unrelated\":true}' WHERE seq = ?1",
            [seq],
        )
        .unwrap();
    }
    let copy_before = rows(&backup);
    assert_ne!(copy_before, before, "the copy differs from the log");

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("holds other rows"),
        "{}",
        said(&out)
    );
    assert_eq!(rows(&db), before, "the log is not changed");
    assert_eq!(rows(&backup), copy_before, "the copy is not overwritten");
}

/// The copy's path goes into a SQLite URI: a directory name with '#', '?' or '%' must still be
/// the path it is, and a copy that cannot be read is still replaced there (T-185).
#[test]
fn the_copy_works_in_a_directory_whose_name_has_url_characters() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100 #1 ?q %23");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FIXTURE), &data);
    let db = project_db(&data);
    let before = rows(&db);
    let backup = db.with_file_name("store.sqlite.pre-planned-tasks");
    std::fs::write(&backup, b"").unwrap();

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(
        rows(&backup),
        before,
        "the copy is complete and keeps the log as it was"
    );
    assert!(rows(&db).iter().any(|r| r.3.contains("search_tasks")));
}
