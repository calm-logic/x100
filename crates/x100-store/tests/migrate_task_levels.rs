//! The one-off rewrite of a log stored before tasks had their own level,
//! `scripts/migrate-task-levels.py`, run on a copy of such a log: `71379007-fernleaf` is the
//! Fernleaf fixture as the build before levels stored it, with tasks four deep. The old shape does
//! not read; once the script has run it reads as its build read it, each task at the level its
//! depth gave it then, and a second run changes nothing.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::Connection;
use x100_core::task::Level;

const OLD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/migrate_task_levels/71379007-fernleaf"
);
const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/migrate-task-levels.py"
);

fn run(python: &Path, dir: &Path) -> Output {
    Command::new(python)
        .arg(SCRIPT)
        .arg(dir)
        .output()
        .expect("python3 runs")
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Every stored event of the project in `dir`, as stored: (seq, at, by, event).
fn rows(dir: &Path) -> Vec<(i64, i64, String, String)> {
    let conn = Connection::open(x100_store::database_path(dir)).unwrap();
    let mut q = conn
        .prepare("SELECT seq, at, by, event FROM events ORDER BY seq")
        .unwrap();
    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn backups(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(".before-task-levels-"))
        })
        .collect();
    out.sort();
    out
}

fn project(data: &Path) -> PathBuf {
    let projects: Vec<PathBuf> = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(projects.len(), 1, "the fixture holds one project");
    projects.into_iter().next().unwrap()
}

#[test]
fn an_old_log_rewritten_once_reads_with_each_task_at_the_level_its_depth_gave_it() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    fixture::restore(Path::new(OLD), data.path());
    let dir = project(data.path());
    let before = rows(&dir);
    assert!(
        fixture::facts(data.path()).is_err(),
        "a log stored before levels no longer reads as it is"
    );

    // While anything holds the project's lock, as a running daemon does, nothing is touched.
    let held = std::fs::File::create(dir.join("store.lock")).unwrap();
    held.try_lock().unwrap();
    let refused = run(&python, data.path());
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused.stdout));
    assert!(
        text(&refused.stderr).contains("stop the daemon first"),
        "{}",
        text(&refused.stderr)
    );
    assert_eq!(rows(&dir), before);
    assert!(backups(&dir).is_empty());
    drop(held);

    let first = run(&python, data.path());
    assert!(first.status.success(), "{}", text(&first.stderr));
    let said = text(&first.stdout);
    assert!(
        said.contains("gave 12 of 661 events") && said.contains("(1 epic, 5 story, 6 task)"),
        "{said}"
    );

    // The original is kept beside the database, as it was.
    let [backup] = backups(&dir).try_into().expect("one backup");
    let conn = Connection::open(&backup).unwrap();
    let kept: i64 = conn
        .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept as usize, before.len());
    // Closed, so SQLite removes the -wal and -shm files reading it made.
    drop(conn);

    // Only the task_opened rows changed, and every other row is as it was, byte for byte.
    let after = rows(&dir);
    assert_eq!(after.len(), before.len());
    let mut changed = 0;
    for (b, a) in before.iter().zip(&after) {
        if b.3.starts_with(r#"{"task_opened":"#) {
            changed += 1;
            assert_eq!((b.0, b.1, &b.2), (a.0, a.1, &a.2));
        } else {
            assert_eq!(b, a);
        }
    }
    assert_eq!(changed, 12);

    // It reads as its build read it: the stored facts, which name no level, all hold.
    let stored: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(OLD).join(fixture::FACTS)).unwrap(),
    )
    .unwrap();
    let found = fixture::facts(data.path()).expect("the rewritten log reads");
    let mut diff = Vec::new();
    fixture::differences(&stored, &found, "", &mut diff);
    assert!(diff.is_empty(), "{diff:#?}");

    // Each task is at the level the old depth rule gave it, worked out here from the tree.
    let [state] = fixture::states(data.path())
        .try_into()
        .expect("one project");
    let mut seen = BTreeSet::new();
    for t in state.tasks() {
        let depth = state.ancestry(t.task.id).len() - 1;
        let old = match depth {
            0 => Level::Epic,
            1 => Level::Story,
            _ => Level::Task,
        };
        assert_eq!(t.level, old, "{} at depth {depth}", t.task.title);
        assert!(t.task.produces.is_empty(), "{}", t.task.title);
        seen.insert(depth);
    }
    assert_eq!(seen, BTreeSet::from([0, 1, 2, 3]), "tasks four deep");

    // A second run changes nothing and keeps no second backup.
    let again = run(&python, data.path());
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(
        text(&again.stdout).contains("nothing to change"),
        "{}",
        text(&again.stdout)
    );
    assert_eq!(rows(&dir), after);
    assert_eq!(backups(&dir), vec![backup]);
}

#[test]
fn a_log_the_driver_set_migration_has_not_been_run_on_is_refused_and_left_as_it_is() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    for event in [
        r#"{"agent":{"agent":"agt_01M74XBRM0XXGXNJ95W4VTS9D4","event":{"driver_set":{"driver":null}}}}"#,
        r#"{"action_proposed":{"request":{"tool":{"call":{"set_driver":{"driver":null}}}}}}"#,
    ] {
        let data = tempfile::tempdir().unwrap();
        fixture::restore(Path::new(OLD), data.path());
        let dir = project(data.path());
        // One row as the driver pin wrote it, which `scripts/drop-driver-set.py` replaces.
        let conn = Connection::open(x100_store::database_path(&dir)).unwrap();
        let (last, at): (i64, i64) = conn
            .query_row("SELECT max(seq), max(at) FROM events", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        conn.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
            (last + 1, at, r#""builder""#, event),
        )
        .unwrap();
        drop(conn);
        let before = rows(&dir);

        let refused = run(&python, data.path());
        assert_eq!(refused.status.code(), Some(1), "{}", text(&refused.stdout));
        let why = text(&refused.stderr);
        assert!(
            why.contains("scripts/drop-driver-set.py")
                && why.contains(&format!("event {}", last + 1)),
            "{why}"
        );
        assert_eq!(rows(&dir), before);
        assert!(backups(&dir).is_empty());
    }
}
