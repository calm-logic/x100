//! The one-off migration `scripts/migrate-issue-statuses.py`, on copies of the logs main's newest
//! builds stored: every scenario of every stored-log fixture main kept (faaf0923, a99332f0,
//! fa0ed3bd and 1262d02a), which main read and which this build refuses until the script has run. After it, every log folds, each task's
//! state is the nearest new one to the state it had, nothing else about a task changed, every
//! row the script does not rewrite is byte for byte as it was, and a second run changes nothing.
//! The kinds no kept log holds (`queued`, `promoted`) are rewritten as the script's own function
//! says, checked on events in their stored shape. A log a daemon holds is refused, by its lock.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rusqlite::Connection;
use serde_json::Value;

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/migrate-issue-statuses.py"
);
/// The logs as main's builds wrote them, one directory per build, kept as this migration's input:
/// the stored-log fixtures hold only logs today's build can read.
const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/issue_statuses_migration"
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

fn project_dbs(data: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .map(|e| e.unwrap().path().join("store.sqlite"))
        .filter(|p| p.exists())
        .collect();
    out.sort();
    out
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

/// Each scenario of each build, `<build>/<scenario>`.
fn scenarios() -> Vec<PathBuf> {
    let dirs = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect()
    };
    let mut out: Vec<PathBuf> = dirs(Path::new(FIXTURES))
        .into_iter()
        .flat_map(|build| dirs(&build))
        .collect();
    out.sort();
    out
}

/// The states a task in `old` may be in after the migration: the nearest new state. A task In
/// progress before is In review if it had been sent back, Pending if its worker never recorded
/// work on it, and In progress otherwise.
fn nearest(old: &str) -> &'static [&'static str] {
    match old {
        "NewIdea" => &["Open"],
        "Queued" => &["Pending"],
        "InProgress" => &["InProgress", "Pending", "InReview"],
        "InReview" | "Promoting" => &["InReview"],
        "Done" => &["Done"],
        "Discarded" => &["Cancelled"],
        other => panic!("a state no earlier build had: {other}"),
    }
}

#[test]
fn every_log_of_the_last_build_reads_after_the_migration_with_each_task_at_its_nearest_state() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let mut refused_before = 0;
    let mut failed = Vec::new();
    let mut moved = Vec::new();
    for scenario in scenarios() {
        let name = scenario
            .strip_prefix(FIXTURES)
            .unwrap()
            .display()
            .to_string();
        let stored: Value =
            serde_json::from_str(&std::fs::read_to_string(scenario.join(fixture::FACTS)).unwrap())
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("x100");
        std::fs::create_dir_all(&data).unwrap();
        fixture::restore(&scenario, &data);
        if fixture::facts(&data).is_err() {
            refused_before += 1;
        }
        let before: Vec<Vec<Row>> = project_dbs(&data).iter().map(|d| rows(d)).collect();

        let out = run(&python, &data);
        if !out.status.success() {
            failed.push(format!("{name}: {}", said(&out)));
            continue;
        }
        let after: Vec<Vec<Row>> = project_dbs(&data).iter().map(|d| rows(d)).collect();
        // Rows keep their place, time and actor; only an event the script names changes.
        for (b, a) in before.iter().zip(&after) {
            assert_eq!(b.len(), a.len(), "{name}: no row is added or removed");
            for (rb, ra) in b.iter().zip(a) {
                assert_eq!((rb.0, rb.1, &rb.2), (ra.0, ra.1, &ra.2), "{name}");
                if rb.3 != ra.3 {
                    let event: Value = serde_json::from_str(&rb.3).unwrap();
                    let kind = event.as_object().unwrap().keys().next().unwrap().clone();
                    assert!(
                        ["task", "task_opened", "action_proposed"].contains(&kind.as_str()),
                        "{name}: event {} of kind {kind} changed",
                        rb.0
                    );
                }
            }
        }
        let found = match fixture::facts(&data) {
            Ok(f) => f,
            Err(e) => {
                failed.push(format!("{name}: does not read after the migration: {e}"));
                continue;
            }
        };
        for (project, old) in stored["projects"].as_object().unwrap() {
            let new = &found["projects"][project];
            for (task, was) in old["tasks"].as_object().unwrap() {
                let now = &new["tasks"][task];
                let (was_state, now_state) = (
                    was["state"].as_str().unwrap(),
                    now["state"].as_str().unwrap_or("missing"),
                );
                if !nearest(was_state).contains(&now_state) {
                    failed.push(format!("{name}: {task} was {was_state}, is {now_state}"));
                }
                if was_state != now_state {
                    moved.push(format!("{was_state} -> {now_state}"));
                }
                // A task sent back, or whose merge failed, was In progress with no report; it is
                // In review now, with changes requested, and keeps its last report.
                let kept_report = was_state == "InProgress" && now_state == "InReview";
                for field in [
                    "title",
                    "ask",
                    "raised_by",
                    "outcome",
                    "summary",
                    "merged",
                    "parent",
                ] {
                    if kept_report && ["outcome", "summary"].contains(&field) {
                        continue;
                    }
                    if was[field] != now[field] {
                        failed.push(format!(
                            "{name}: {task}'s {field} was {} and is {}",
                            was[field], now[field]
                        ));
                    }
                }
            }
        }
        // Run again, it changes nothing.
        let again = run(&python, &data);
        assert!(again.status.success(), "{name}: {}", said(&again));
        let twice: Vec<Vec<Row>> = project_dbs(&data).iter().map(|d| rows(d)).collect();
        assert_eq!(twice, after, "{name}: a second run changes nothing");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(
        refused_before > 0,
        "some logs of the last build hold the old shapes, which this build refuses"
    );
    moved.sort();
    moved.dedup();
    println!("states that moved: {moved:?}");
}

#[test]
fn the_kinds_no_kept_log_holds_are_rewritten_as_the_new_build_reads_them() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let assignment = r#"{"delegator":{"agent":"agt_01M8PX3W1PARPGS8EMTMET6XGN"},"assignee":"agt_01M8PX3W1PARPGS8EMTMET6XGM","effort":"low"}"#;
    let cases = [
        (
            format!(r#"{{"task":{{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":{{"queued":{assignment}}}}}}}"#),
            format!(r#"{{"task":{{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":{{"delegated":{assignment}}}}}}}"#),
        ),
        (
            r#"{"task":{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":"promoted"}}"#.into(),
            r#"{"task":{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":"started"}}"#.into(),
        ),
        (
            r#"{"task":{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":{"merge_failed":{"conflict":"the project's check command `x` failed"}}}}"#.into(),
            r#"{"task":{"task":"tsk_01M8PX3WD1Z8B4BXWV4XK5QVSZ","event":{"merge_failed":{"conflict":"the project's check command `x` failed","by":"check"}}}}"#.into(),
        ),
        (
            r#"{"action_proposed":{"request":{"tool":{"call":{"search_tasks":{"status":["new_idea","queued","assigned","in_progress"]}}}}}}"#.into(),
            r#"{"action_proposed":{"request":{"tool":{"call":{"search_tasks":{"status":["open","pending","in_progress"]}}}}}}"#.into(),
        ),
    ];
    let script = format!(
        "import importlib.util, json, sys\n\
         spec = importlib.util.spec_from_file_location('m', {SCRIPT:?})\n\
         m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)\n\
         for line in sys.stdin:\n    \
           out = m.rewritten(json.loads(line))\n    \
           print(json.dumps(out[0], separators=(',', ':')) if out else 'unchanged')\n"
    );
    let mut child = Command::new(&python)
        .arg("-I")
        .arg("-c")
        .arg(&script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        for (old, _) in &cases {
            writeln!(stdin, "{old}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let lines: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
    assert_eq!(lines.len(), cases.len(), "{}", said(&out));
    for ((_, want), got) in cases.iter().zip(lines) {
        let (want, got): (Value, Value) = (
            serde_json::from_str(want).unwrap(),
            serde_json::from_str(got).unwrap(),
        );
        assert_eq!(got, want);
    }
    // The task events in their new shape are what this build stores.
    for (_, new) in &cases[..3] {
        let event: Value = serde_json::from_str(new).unwrap();
        let task_event = event["task"]["event"].clone();
        let read: Result<x100_core::task::TaskEvent, _> = serde_json::from_value(task_event);
        assert!(read.is_ok(), "{new}: {read:?}");
    }
}

#[test]
fn a_log_a_daemon_holds_is_refused_and_left_as_it_was() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let scenario = scenarios().into_iter().next().expect("a scenario");
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(&scenario, &data);
    let before: Vec<Vec<Row>> = project_dbs(&data).iter().map(|d| rows(d)).collect();
    let held = x100_store::open_daemon_log(
        &data,
        std::sync::Arc::new(x100_core::time::FakeClock::new(
            x100_core::time::Timestamp::from_millis(0),
        )),
    );
    assert!(held.is_ok(), "the daemon's log opens and holds its lock");
    let out = run(&python, &data);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("is held"), "{}", said(&out));
    drop(held);
    let after: Vec<Vec<Row>> = project_dbs(&data).iter().map(|d| rows(d)).collect();
    assert_eq!(before, after);
}
