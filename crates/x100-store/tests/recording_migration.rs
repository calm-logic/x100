//! The one-off migration `scripts/merge-recording-evidence.py`, on a log in the shape the build
//! before this one wrote. There a recording's file carried an `evidence` field, and the recorder
//! wrote an `evidence_recorded` row after the file for the item the thread shows; a file recorded
//! before that row existed had the field alone. The log built here holds a pair, a file alone, a
//! builder's file with the field empty, and a screenshot's item on the pair's file.
//!
//! After the script, every row keeps its sequence number and its text, except the rows it had to
//! rewrite; the pair's file loses its field; the file alone becomes one `recording_added` row with
//! its item; and the log folds with exactly one evidence item per recording, shown once in its
//! task's thread. A second run changes nothing, and a log a daemon holds, or one that still holds
//! a call an earlier migration removes, is refused and changed in no way.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::Connection;
use serde_json::{Value, json};
use x100_core::comment::{Said, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, EvidenceItem, EvidenceKind, Step};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::id::{EnvironmentId, EvidenceId, FileId};
use x100_core::party::{Actor, Party};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/merge-recording-evidence.py"
);

/// One row of the log: its sequence number, its time, its actor and its event, as text.
type Row = (i64, String, String, String);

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

/// The old-shape log: fernleaf's own rows, then the recordings the build before this one wrote.
fn old_log() -> Vec<(Value, Actor, Value, Option<Value>)> {
    let f = fernleaf();
    let mut rows: Vec<(Value, Actor, Value, Option<Value>)> = f
        .log
        .iter()
        .map(|e| {
            (
                serde_json::to_value(&e.at).unwrap(),
                e.by.clone(),
                serde_json::to_value(&e.event).unwrap(),
                None,
            )
        })
        .collect();

    let agent = f.frontend;
    let at = json!(0);
    let file = |id: FileId, name: &str| FileRef {
        id,
        name: name.into(),
        media_type: "image/gif".into(),
        size: 40_000,
        hash: ContentHash(format!("sha256:{name}")),
        added_by: Party::Agent(agent),
        attached_to: None,
    };
    // The old build wrote the field on every file, empty for those that were not recordings.
    let with_evidence = |file: &FileRef, evidence: Option<Evidence>| {
        let mut v = serde_json::to_value(file).unwrap();
        v["evidence"] = serde_json::to_value(evidence).unwrap();
        json!({ "file_added": v })
    };

    // The pair: the file, then the item the recorder wrote, which the thread shows.
    let pair = FileId::from_u128(0x71);
    let pair_task = f.api;
    let steps = vec![Step::Type {
        into: "#text".into(),
        text: "Buy milk".into(),
    }];
    let evidence = Evidence {
        task: pair_task,
        of: "http://127.0.0.1:40123/".into(),
        steps: steps.clone(),
    };
    rows.push((
        at.clone(),
        Actor::Agent(agent),
        with_evidence(&file(pair, "todo-page.gif"), Some(evidence)),
        None,
    ));
    let item = EvidenceItem {
        id: EvidenceId::from_u128(0x7e1),
        task: pair_task,
        comment: None,
        captured_on: EnvironmentId::local(),
        by: Party::Agent(agent),
        kind: EvidenceKind::BrowserRecording {
            of: "http://127.0.0.1:40123/".into(),
            steps,
        },
        file: Some(pair),
        summary: "Recorded http://127.0.0.1:40123/ (3 frames)".into(),
    };
    rows.push((
        at.clone(),
        Actor::Agent(agent),
        serde_json::to_value(ProjectEvent::EvidenceRecorded(item)).unwrap(),
        None,
    ));

    // A recording from before the item existed: the file alone, with its field.
    let alone = FileId::from_u128(0x72);
    let site_task = f.site;
    rows.push((
        at.clone(),
        Actor::Agent(agent),
        with_evidence(
            &file(alone, "old.gif"),
            Some(Evidence {
                task: site_task,
                of: "about.html".into(),
                steps: vec![Step::Visit("/".into())],
            }),
        ),
        None,
    ));

    // A builder's file: the field is there and empty.
    let picked = FileId::from_u128(0x73);
    rows.push((
        at,
        Actor::Builder,
        with_evidence(
            &FileRef {
                added_by: Party::Builder,
                ..file(picked, "sketch.gif")
            },
            None,
        ),
        None,
    ));
    rows
}

/// A data directory holding one project whose log is `rows`, as the build before this one stored
/// it: the `events` table and the daemon's lock files, which the script takes.
fn write_data(data: &Path, rows: &[(Value, Actor, Value, Option<Value>)]) -> PathBuf {
    std::fs::create_dir_all(data).unwrap();
    std::fs::write(data.join("daemon.sqlite"), b"").unwrap();
    let project = data.join("projects/prj_01M8RECORDINGS");
    std::fs::create_dir_all(&project).unwrap();
    let db = project.join("store.sqlite");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE events (seq INTEGER PRIMARY KEY, at TEXT NOT NULL, by TEXT NOT NULL, \
         event TEXT NOT NULL);",
    )
    .unwrap();
    for (i, (at, by, event, _)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
            (
                i as i64 + 1,
                at.to_string(),
                serde_json::to_string(by).unwrap(),
                event.to_string(),
            ),
        )
        .unwrap();
    }
    db
}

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

/// The log as today's build reads it, one envelope per row.
fn folded(rows: &[Row]) -> ProjectState {
    let mut state = ProjectState::default();
    for (seq, at, by, event) in rows {
        let envelope = Envelope {
            seq: Seq(*seq as u64),
            at: serde_json::from_str::<Timestamp>(at).unwrap(),
            by: serde_json::from_str(by).unwrap(),
            event: serde_json::from_str::<ProjectEvent>(event)
                .unwrap_or_else(|e| panic!("row {seq} does not read: {e}: {event}")),
        };
        state
            .apply(&envelope)
            .unwrap_or_else(|e| panic!("row {seq} does not fold: {e:?}"));
    }
    state
}

fn the_row(rows: &[Row], seq: i64) -> &Row {
    rows.iter().find(|r| r.0 == seq).unwrap()
}

#[test]
fn the_pair_keeps_its_item_and_the_file_alone_becomes_one_item() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    let db = write_data(&data, &old_log());
    let before = rows(&db);
    let n = before.len() as i64;
    let (pair_file, pair_item, alone_file) = (n - 3, n - 2, n - 1);
    assert!(the_row(&before, alone_file).3.contains("old.gif"));

    let first = run(&python, &data);
    assert!(first.status.success(), "{}", said(&first));
    let after = rows(&db);

    // No row is deleted, and every sequence number is the same.
    assert_eq!(
        after.iter().map(|r| r.0).collect::<Vec<_>>(),
        before.iter().map(|r| r.0).collect::<Vec<_>>()
    );
    // Every row but the two it had to rewrite is byte for byte as it was.
    for (a, b) in after.iter().zip(&before) {
        if a.0 == pair_file || a.0 == alone_file {
            continue;
        }
        assert_eq!(a, b, "row {} changed", a.0);
    }

    // The pair's file loses its field and keeps the item row the recorder wrote.
    let file_row: Value = serde_json::from_str(&the_row(&after, pair_file).3).unwrap();
    assert!(
        file_row["file_added"].get("evidence").is_none(),
        "{file_row}"
    );
    assert_eq!(the_row(&after, pair_item), the_row(&before, pair_item));

    // The file alone becomes one row that holds its file and its item, under the id the fold gave
    // it before, so anything that cited it still finds it.
    let alone_row: Value = serde_json::from_str(&the_row(&after, alone_file).3).unwrap();
    assert!(alone_row.get("file_added").is_none(), "{alone_row}");
    let recording = &alone_row["recording_added"];
    assert!(recording["file"].get("evidence").is_none(), "{alone_row}");
    assert_eq!(
        recording["evidence"]["id"],
        json!(format!("evi_{}", &FileId::from_u128(0x72).to_string()[4..])),
    );

    // The log folds with one evidence item per recording, and each shows once in its thread.
    let state = folded(&after);
    let mut recordings: Vec<_> = state
        .evidences()
        .filter(|e| e.item.is_recording())
        .map(|e| e.item.id)
        .collect();
    recordings.sort();
    let mut expected = vec![
        EvidenceId::from_u128(0x7e1),
        EvidenceId::new(FileId::from_u128(0x72).ulid()),
    ];
    expected.sort();
    assert_eq!(recordings, expected);
    let pair_task = fernleaf().api;
    let thread = state.thread(Target::Task(pair_task)).unwrap();
    let shown: Vec<_> = thread
        .iter()
        .filter_map(|e| match e.said {
            Said::EvidenceItem { evidence, .. } => Some(evidence),
            _ => None,
        })
        .collect();
    assert_eq!(shown, vec![EvidenceId::from_u128(0x7e1)]);

    // A second run changes nothing.
    let second = run(&python, &data);
    assert!(second.status.success(), "{}", said(&second));
    assert_eq!(rows(&db), after);
}

#[test]
fn a_log_a_daemon_holds_is_refused_and_changes_nothing() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    let db = write_data(&data, &old_log());
    let before = rows(&db);
    let held = File::create(data.join("daemon.lock")).unwrap();
    held.try_lock().expect("the test takes the daemon's lock");

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("held"),
        "{}",
        said(&out)
    );
    assert_eq!(rows(&db), before);
}

#[test]
fn a_log_that_still_holds_a_call_an_earlier_migration_removes_is_refused() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    let mut log = old_log();
    log.push((
        json!(0),
        Actor::Builder,
        json!({ "action_proposed": { "request": { "tool": { "call": { "list_planned_tasks": {} } } } } }),
        None,
    ));
    let db = write_data(&data, &log);
    let before = rows(&db);

    let out = run(&python, &data);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("migrate-planned-tasks.py"),
        "{}",
        said(&out)
    );
    assert_eq!(rows(&db), before);
}
