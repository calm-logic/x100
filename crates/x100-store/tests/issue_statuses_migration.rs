//! The one-off migration `scripts/migrate-issue-statuses.py`, on copies of the logs main's newest
//! builds stored: every scenario of every stored-log fixture main kept (faaf0923, a99332f0,
//! fa0ed3bd and 1262d02a), which main read and which this build refuses until the script has run. After it, every log folds, each task's
//! state is the nearest new one to the state it had, nothing else about a task changed, every
//! row the script does not rewrite is byte for byte as it was, and a second run changes nothing.
//! The kinds no kept log holds (`queued`, `promoted`) are rewritten as the script's own function
//! says, checked on events in their stored shape. A log a daemon holds is refused, by its lock.
//! A task handed on whole and merged, which the builder's live logs show going on afterwards, is
//! Done at its first merge, with each later row its comment or removed, checked on the shapes the
//! live logs stored. The script folds what it wrote with this build's `x100-fold-check`, and puts
//! the logs back when that fails.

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

/// The fold check of this build, which the script runs on what it rewrote.
const CHECK: &str = env!("CARGO_BIN_EXE_x100-fold-check");

fn run(python: &Path, data: &Path) -> Output {
    Command::new(python)
        .arg("-I")
        .arg(SCRIPT)
        .arg(data)
        .arg(CHECK)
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
        // These fixtures also predate removal of lab sessions. Apply that independent rewrite
        // before measuring the changes made by the issue-status migration.
        let cleanup = Command::new(&python)
            .args([
                "-I",
                "-B",
                "-c",
                "import pathlib, runpy, sys
migrate = runpy.run_path(sys.argv[1])['migrate']
for db in pathlib.Path(sys.argv[2]).glob('projects/*/store.sqlite'): migrate(db)",
            ])
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../scripts/migrate-remove-trials.py"
            ))
            .arg(&data)
            .output()
            .unwrap();
        assert!(cleanup.status.success(), "{name}: {}", said(&cleanup));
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

// Tasks handed on whole that went on after their first merge, as the builder's live logs hold
// them (2026-12-02). Before then a handed task came back to the agent that handed it on when its
// merge landed, and was reported, reviewed and merged again at each level above. The new fold
// has it Done at the first merge, so each row after it is rewritten: what an agent said is its
// comment on the task, everything else is `removed`. Each scenario below is one real shape,
// written onto the fernleaf log of build faaf0923, whose chief, Tech lead and Frontend worker
// play the parts.

const FERNLEAF: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/issue_statuses_migration/faaf0923/fernleaf"
);
const CHIEF: &str = "agt_01M74XBRM0ERK4PGVD72P9GPQK";
const LEAD: &str = "agt_01M74XBRM0DSBRKN1KCXTPCEFR";
const WORKER: &str = "agt_01M74XBRM0KSBV866QETBA51FH";

/// Rows appended to a project's log in their stored shape, each after the last.
struct Log {
    conn: Connection,
    seq: i64,
    at: i64,
}

impl Log {
    fn open(db: &Path) -> Log {
        let conn = Connection::open(db).unwrap();
        let (seq, at): (i64, i64) = conn
            .query_row(
                "SELECT seq, at FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        Log { conn, seq, at }
    }

    /// Appends `event` by `by` (`"daemon"`, `"builder"` or an agent id) and returns its seq.
    fn push(&mut self, by: &str, event: Value) -> i64 {
        self.seq += 1;
        self.at += 1_000;
        let by = if by.starts_with("agt_") {
            serde_json::json!({ "agent": by })
        } else {
            Value::String(by.into())
        };
        self.conn
            .execute(
                "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![self.seq, self.at, by.to_string(), event.to_string()],
            )
            .unwrap();
        self.seq
    }

    fn task(&mut self, by: &str, task: &str, event: Value) -> i64 {
        self.push(
            by,
            serde_json::json!({ "task": { "task": task, "event": event } }),
        )
    }

    fn report(&mut self, by: &str, task: &str, summary: &str) -> i64 {
        self.task(
            by,
            task,
            serde_json::json!({ "reported": { "outcome": "completed", "summary": summary, "shown": "nothing" } }),
        )
    }

    fn hand_on(&mut self, kind: &str, from: &str, to: &str, task: &str) -> i64 {
        self.task(
            from,
            task,
            serde_json::json!({ kind: { "delegator": { "agent": from }, "assignee": to, "effort": "medium" } }),
        )
    }

    fn merge(&mut self, task: &str, commit: &str) -> i64 {
        self.push(
            "daemon",
            serde_json::json!({ "merge_prepared": { "task": task, "commit": commit } }),
        );
        self.task(
            "daemon",
            task,
            serde_json::json!({ "merged": { "commit": commit } }),
        )
    }

    /// Opens `task` as the builder's work for the chief, hands it on down `chain` (each agent to
    /// the next), and has the last report it and the one before accept and merge it at `commit`.
    fn handed_and_merged(&mut self, task: &str, chain: &[&str], commit: &str) {
        self.push(
            CHIEF,
            serde_json::json!({ "task_opened": {
                "task": { "id": task, "title": "Handed on", "ask": "Do it.", "part": null,
                          "raised_by": "builder", "attachments": [], "parent": null },
                "opening": { "delegated": { "delegator": "builder", "assignee": CHIEF, "effort": "high" } },
            } }),
        );
        let mut from = CHIEF;
        for to in chain {
            self.hand_on("delegated", from, to, task);
            from = to;
        }
        self.report(from, task, "The work is done.");
        let reviewer = if chain.len() > 1 {
            chain[chain.len() - 2]
        } else {
            CHIEF
        };
        self.task(reviewer, task, serde_json::json!({ "reviewed": "accept" }));
        self.merge(task, commit);
    }
}

/// What the script made of each scenario row: a comment by whom, saying what, or removed.
#[derive(Debug, PartialEq)]
enum Became {
    Comment(&'static str, String),
    Removed,
}

fn stored(db: &Path, seq: i64) -> Value {
    let conn = Connection::open(db).unwrap();
    let text: String = conn
        .query_row("SELECT event FROM events WHERE seq = ?1", [seq], |r| {
            r.get(0)
        })
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn every_row_after_a_handed_tasks_first_merge_becomes_its_comment_or_is_removed_and_the_log_folds()
{
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FERNLEAF), &data);
    let db = project_dbs(&data).remove(0);
    let mut log = Log::open(&db);
    let mut expect: Vec<(i64, Became)> = Vec::new();
    let comment = |by, text: &str| Became::Comment(by, text.to_owned());

    // File Converter, events 695 to 890: worker → Tech → chief, one commit merged three times.
    let three = "tsk_01M8VZ1M127N979CCQW4F2G34K";
    log.handed_and_merged(
        three,
        &[LEAD, WORKER],
        "30398a5affcf0c6d56b0529e013c84334ab1fa35",
    );
    let s = log.report(LEAD, three, "Landed on main as 30398a5.");
    expect.push((s, comment(LEAD, "Landed on main as 30398a5.")));
    let s = log.task(CHIEF, three, serde_json::json!({ "reviewed": "accept" }));
    expect.push((s, Became::Removed));
    let s = log.task(
        "daemon",
        three,
        serde_json::json!({ "merged": { "commit": "30398a5affcf0c6d56b0529e013c84334ab1fa35" } }),
    );
    expect.push((s, Became::Removed));
    let s = log.task(
        CHIEF,
        three,
        serde_json::json!({ "reported": { "outcome": "completed", "summary": "The File Converter is on main.",
                                          "shown": { "recorded": ["fil_01M8W0F7VK83Q1D4ZX1ZJYRE1Y"] } } }),
    );
    expect.push((
        s,
        comment(
            CHIEF,
            "The File Converter is on main.\n\nRecordings: fil_01M8W0F7VK83Q1D4ZX1ZJYRE1Y",
        ),
    ));
    let s = log.task("daemon", three, serde_json::json!({ "reviewed": "accept" }));
    expect.push((s, Became::Removed));
    let s = log.task(
        "daemon",
        three,
        serde_json::json!({ "merged": { "commit": "30398a5affcf0c6d56b0529e013c84334ab1fa35" } }),
    );
    expect.push((s, Became::Removed));

    // ML Tutor, event 16365: the chief notes progress after the merge, reports, and its own
    // commit lands through the builder's accept.
    let tutor = "tsk_01M8JN4M3ZJ4BY7VD96XQER8V0";
    log.handed_and_merged(tutor, &[LEAD], "17b017ba00000000000000000000000000000000");
    let s = log.task(
        CHIEF,
        tutor,
        serde_json::json!({ "progress_noted": { "note": "Checking it.", "done": 90 } }),
    );
    expect.push((s, Became::Removed));
    let s = log.report(CHIEF, tutor, "Done, and checked.");
    expect.push((s, comment(CHIEF, "Done, and checked.")));
    let s = log.task("daemon", tutor, serde_json::json!({ "reviewed": "accept" }));
    expect.push((s, Became::Removed));
    let s = log.push("daemon", serde_json::json!({ "merge_prepared": { "task": tutor, "commit": "42922a7400000000000000000000000000000000" } }));
    expect.push((s, Became::Removed));
    let s = log.task(
        "daemon",
        tutor,
        serde_json::json!({ "merged": { "commit": "42922a7400000000000000000000000000000000" } }),
    );
    expect.push((s, Became::Removed));

    // x100's T-107: sent back after the merge, handed on again, the daemon's failure reports,
    // and a discard at review that ends it.
    let sweep = "tsk_01M8JPKSTQA6G3X22NK373YHYW";
    log.handed_and_merged(
        sweep,
        &[LEAD, WORKER],
        "3292506b00000000000000000000000000000000",
    );
    let s = log.report(LEAD, sweep, "The sweep is merged.");
    expect.push((s, comment(LEAD, "The sweep is merged.")));
    let s = log.task(CHIEF, sweep, serde_json::json!({ "reviewed": { "send_back": { "note": "Prepare a forward checkpoint.", "effort": null } } }));
    expect.push((s, comment(CHIEF, "Prepare a forward checkpoint.")));
    let s = log.hand_on("delegated", LEAD, WORKER, sweep);
    expect.push((s, Became::Removed));
    let s = log.task(
        "daemon",
        sweep,
        serde_json::json!({ "reported": { "outcome": { "failed": { "driver_failures": [
            { "error": { "detail": "could not read the working directory", "provider": null } }
        ] } }, "summary": "Its drivers failed.", "shown": "nothing" } }),
    );
    expect.push((s, Became::Removed));
    let s = log.task(LEAD, sweep, serde_json::json!({ "reviewed": { "send_back": { "note": "Try again.", "effort": null } } }));
    expect.push((s, comment(LEAD, "Try again.")));
    let s = log.task(
        WORKER,
        sweep,
        serde_json::json!({ "progress_noted": { "note": "Working.", "done": null } }),
    );
    expect.push((s, Became::Removed));
    let s = log.task(
        WORKER,
        sweep,
        serde_json::json!({ "reported": { "outcome": { "failed": { "assignee": { "reason": "It is already on main." } } },
                                          "summary": "Nothing left to do.", "shown": "nothing" } }),
    );
    expect.push((
        s,
        comment(
            WORKER,
            "Reported as failed: It is already on main.\n\nNothing left to do.",
        ),
    ));
    let s = log.task(LEAD, sweep, serde_json::json!({ "reviewed": { "discard": { "reason": "Its one change is already on main." } } }));
    expect.push((s, comment(LEAD, "Its one change is already on main.")));

    // x100's T-084 and T-239: queued again to the worker after the merge, urgent and sized, then
    // promoted, a failed merge, the builder's approval of the held merge, and a second commit.
    let again = "tsk_01M8J9SM356FHH444KJ2VQV5YY";
    log.handed_and_merged(
        again,
        &[LEAD, WORKER],
        "ee580df500000000000000000000000000000000",
    );
    for event in [
        serde_json::json!({ "queued": { "delegator": { "agent": LEAD }, "assignee": WORKER, "effort": "high" } }),
        serde_json::json!({ "priority_set": "urgent" }),
        serde_json::json!({ "size_set": { "size": 3, "why": "set when delegated" } }),
    ] {
        let s = log.task(LEAD, again, event);
        expect.push((s, Became::Removed));
    }
    let s = log.task("daemon", again, serde_json::json!("promoted"));
    expect.push((s, Became::Removed));
    let s = log.task(
        WORKER,
        again,
        serde_json::json!({ "reported": { "outcome": "completed", "summary": "Landed on main.",
                                          "shown": { "missing": { "pages": ["site/index.html"], "why": "No browser here." } } } }),
    );
    expect.push((
        s,
        comment(
            WORKER,
            "Landed on main.\n\nNo recording of site/index.html: No browser here.",
        ),
    ));
    let s = log.task(LEAD, again, serde_json::json!({ "reviewed": "accept" }));
    expect.push((s, Became::Removed));
    let s = log.task("daemon", again, serde_json::json!({ "merge_failed": { "conflict": "merging x100/a-b conflicts in docs/MCP.md" } }));
    expect.push((s, Became::Removed));
    let s = log.report(WORKER, again, "Conflict fixed.");
    expect.push((s, comment(WORKER, "Conflict fixed.")));
    let s = log.task(LEAD, again, serde_json::json!({ "reviewed": "accept" }));
    expect.push((s, Became::Removed));
    let s = log.push("daemon", serde_json::json!({ "merge_prepared": { "task": again, "commit": "ad9e6bed00000000000000000000000000000000" } }));
    expect.push((s, Became::Removed));
    let s = log.push(
        "builder",
        serde_json::json!({ "merge_approved": { "task": again, "approval": {
            "commit": "ad9e6bed00000000000000000000000000000000",
            "onto": "cc94ecce00000000000000000000000000000000",
            "change": "0d8c549cc5c6b6ff2e56e8e065fbc379ec2945b9af3bb18a38efeec6801402a8" } } }),
    );
    expect.push((s, Became::Removed));
    let s = log.task(
        "daemon",
        again,
        serde_json::json!({ "merged": { "commit": "ad9e6bed00000000000000000000000000000000" } }),
    );
    expect.push((s, Became::Removed));

    // Handed on again after the merge, with nothing merged since: the script names it.
    let open = "tsk_01M8M4KWCJPEE6341HCEQ58D7H";
    log.handed_and_merged(
        open,
        &[LEAD, WORKER],
        "c5bb3c0700000000000000000000000000000000",
    );
    let s = log.hand_on("queued", LEAD, WORKER, open);
    expect.push((s, Became::Removed));
    drop(log);

    let before = rows(&db);
    let out = run(&python, &data);
    assert!(out.status.success(), "{}", said(&out));
    let printed = said(&out);
    assert!(
        printed.contains("done: this build folds every project"),
        "{printed}"
    );
    let named: Vec<&str> = printed
        .lines()
        .filter(|l| l.trim_start().starts_with("T-"))
        .collect();
    assert_eq!(named.len(), 2, "{printed}");
    assert!(named.iter().any(|l| l.ends_with(sweep)), "{printed}");
    assert!(named.iter().any(|l| l.ends_with(open)), "{printed}");

    for (seq, became) in &expect {
        let event = stored(&db, *seq);
        let original: Value = serde_json::from_str(&before[*seq as usize - 1].3).unwrap();
        let got = if let Some(c) = event.get("commented") {
            let by = c["by"]["agent"].as_str().unwrap();
            let who = [CHIEF, LEAD, WORKER]
                .into_iter()
                .find(|a| *a == by)
                .unwrap();
            assert_eq!(c["on"], original["task"]["task"], "event {seq}");
            Became::Comment(who, c["body"].as_str().unwrap().to_owned())
        } else if let Some(r) = event.get("removed") {
            assert_eq!(r["migration"], "2026-12-02", "event {seq}");
            // The row is kept whole in what it says, so nothing it held is lost.
            assert!(
                r["what"].as_str().unwrap().ends_with(&original.to_string()),
                "event {seq}: {r}"
            );
            Became::Removed
        } else {
            panic!("event {seq} was not rewritten: {event}");
        };
        assert_eq!(&got, became, "event {seq}");
    }

    let state = fixture::states(&data).remove(0);
    let task = |id: &str| state.task(id.parse().unwrap()).unwrap();
    for (id, first) in [
        (three, "30398a5affcf0c6d56b0529e013c84334ab1fa35"),
        (tutor, "17b017ba00000000000000000000000000000000"),
        (sweep, "3292506b00000000000000000000000000000000"),
        (again, "ee580df500000000000000000000000000000000"),
        (open, "c5bb3c0700000000000000000000000000000000"),
    ] {
        let t = task(id);
        assert_eq!(t.state.name(), "Done", "{id}");
        let merges: Vec<String> = t.merges.iter().map(|c| c.0.clone()).collect();
        assert_eq!(merges, [first], "{id}: one merge, the first");
    }
    let comments: Vec<String> = task(three)
        .thread
        .iter()
        .filter_map(|e| e.comment())
        .map(|c| c.body.clone())
        .collect();
    assert_eq!(
        comments,
        [
            "Landed on main as 30398a5.",
            "The File Converter is on main.\n\nRecordings: fil_01M8W0F7VK83Q1D4ZX1ZJYRE1Y"
        ]
    );

    let after = rows(&db);
    let again_run = run(&python, &data);
    assert!(again_run.status.success(), "{}", said(&again_run));
    assert_eq!(rows(&db), after, "a second run changes nothing");
}

#[test]
fn a_log_this_build_still_refuses_after_the_rewrite_is_put_back_and_the_migration_is_not_done() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("x100");
    std::fs::create_dir_all(&data).unwrap();
    fixture::restore(Path::new(FERNLEAF), &data);
    let db = project_dbs(&data).remove(0);
    let mut log = Log::open(&db);
    let task = "tsk_01M8VZ1M127N979CCQW4F2G34K";
    log.handed_and_merged(
        task,
        &[LEAD, WORKER],
        "30398a5affcf0c6d56b0529e013c84334ab1fa35",
    );
    log.report(LEAD, task, "Landed.");
    // A row no rule of the script covers, which the new fold refuses: a report on no task.
    log.report(
        LEAD,
        "tsk_01M8VZ1M127N979CCQW4F2G34M",
        "On a task never opened.",
    );
    drop(log);
    let before = rows(&db);

    let out = run(&python, &data);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("NOT DONE"), "{}", said(&out));
    assert!(said(&out).contains("put back the log"), "{}", said(&out));
    assert_eq!(rows(&db), before, "the log is as it was before the run");
}
