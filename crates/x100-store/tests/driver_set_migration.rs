//! The one-off migration `scripts/drop-driver-set.py` (tsk_01M8M0Q1VAPF87HY7S0CCTDPCT and
//! tsk_01M8M4N1B8DTPEMNRZG58RJJHA), on a copy of a stored log in the shape this project's log
//! has, written as the build before PRD-83 (d918b63b^1) wrote it, in this order:
//!
//! 1. the builder's first message at an effort outside the chief's range (`max`, against
//!    medium to high), which then let the chief's driver start beyond its range;
//! 2. the chief's driver starting at that effort while the message waits in its inbox;
//! 3. in the middle of the log, with the chief's and a lead's later events after it: a routine
//!    `set_driver` call and its `driver_set`; a `set_driver` held, waited on, approved and
//!    carried out, its decision delivered to the chief and handled by its next turn; one still
//!    held; and the builder's clearing of the pin;
//! 4. a lead added with a `driver` field, as `form_team` could write it then.
//!
//! Today's build refuses the log before the script. After it, the log opens with the same team,
//! tasks, specs, messages and actions as the same log written with no pin. Every other row is
//! byte for byte as it was, a second run changes nothing, and a log a daemon holds is refused, by
//! its lock. The chief's start beyond its range opens since the range is a rule of admission
//! (`ProjectState::admit`), and a new such start is still refused at append.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use rusqlite::{Connection, params};
use serde_json::Value;
use x100_core::driver::Driver;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::Corrupt;
use x100_core::id::DriverId;
use x100_core::message::ChatPick;
use x100_core::party::Actor;
use x100_core::time::{FakeClock, Timestamp};
use x100_store::{Error, ProjectStore};

/// A fixture of a build before this one's stored-shape change, whose log today's build reads.
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/stored_logs/f44d6fa7/fernleaf"
);
const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/drop-driver-set.py"
);

const CEO: &str = "agt_01M74XBRM0XXGXNJ95W4VTS9D4";
/// The chief's second driver, whose turn the pin's events fall in.
const DRIVER: &str = "drv_01M74XBRM0YSZM5QDD5HK4TP9G";
const PIN: &str = r#"{"model":"claude-opus-5-5"}"#;
const ROUTINE: &str = "act_01M8M4N1B8DTPEMNRZG58RJ001";
const DECIDED: &str = "act_01M8M4N1B8DTPEMNRZG58RJ002";
const PENDING: &str = "act_01M8M4N1B8DTPEMNRZG58RJ003";
const WAIT: &str = "wai_01M8M4N1B8DTPEMNRZG58RJ004";
const ITEM: &str = "inb_01M8M4N1B8DTPEMNRZG58RJ005";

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

/// Puts `log` in place of the project's events, numbered from 1 in order.
fn write(db: &Path, log: &[(i64, String, String)]) {
    let conn = Connection::open(db).unwrap();
    conn.execute("DELETE FROM events", []).unwrap();
    for (i, (at, by, event)) in log.iter().enumerate() {
        conn.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
            params![i as i64 + 1, at, by, event],
        )
        .unwrap();
    }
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

fn clock() -> Arc<FakeClock> {
    Arc::new(FakeClock::new(Timestamp::from_millis(0)))
}

/// The pin's events, as the build before PRD-83 wrote them, each with its actor.
fn pin_events() -> Vec<(String, String)> {
    let chief = format!(r#"{{"agent":"{CEO}"}}"#);
    let daemon = r#""daemon""#.to_owned();
    let builder = r#""builder""#.to_owned();
    let proposed = |act: &str| {
        format!(
            r#"{{"action_proposed":{{"id":"{act}","agent":"{CEO}","request":{{"tool":{{"driver":"{DRIVER}","call":{{"set_driver":{{"agent":"{CEO}","driver":{PIN}}}}}}}}}}}}}"#
        )
    };
    let step =
        |act: &str, event: &str| format!(r#"{{"action":{{"action":"{act}","event":{event}}}}}"#);
    let classified = r#"{"classified":{"kind":"other","risk":"low","by":"rules","why":"Changes the project's own records and nothing outside it. [tool.routine]"}}"#;
    let agent = |event: &str| format!(r#"{{"agent":{{"agent":"{CEO}","event":{event}}}}}"#);
    vec![
        // A routine pin, through at once.
        (chief.clone(), proposed(ROUTINE)),
        (daemon.clone(), step(ROUTINE, classified)),
        (daemon.clone(), step(ROUTINE, r#""allowed""#)),
        (chief.clone(), agent(&format!(r#"{{"driver_set":{PIN}}}"#))),
        (daemon.clone(), step(ROUTINE, r#""carried_out""#)),
        // One held for the builder, which the chief waits on, approved and carried out.
        (chief.clone(), proposed(DECIDED)),
        (daemon.clone(), step(DECIDED, classified)),
        (daemon.clone(), step(DECIDED, r#""held""#)),
        (
            chief.clone(),
            agent(&format!(
                r#"{{"wait_opened":{{"id":"{WAIT}","on":{{"decision":"{DECIDED}"}},"deadline":1794474000000,"deadline_job":"job_01M8M4N1B8DTPEMNRZG58RJ006"}}}}"#
            )),
        ),
        (builder.clone(), step(DECIDED, r#""approved""#)),
        (daemon.clone(), agent(&format!(r#"{{"driver_set":{PIN}}}"#))),
        (daemon.clone(), step(DECIDED, r#""carried_out""#)),
        (
            daemon.clone(),
            agent(&format!(
                r#"{{"delivered":{{"item":"{ITEM}","what":{{"decision":{{"action":"{DECIDED}","decision":"approved","result":"Pinned."}}}}}}}}"#
            )),
        ),
        (
            daemon.clone(),
            agent(&format!(
                r#"{{"wait_ended":{{"wait":"{WAIT}","end":"satisfied"}}}}"#
            )),
        ),
        // One still held.
        (chief.clone(), proposed(PENDING)),
        (daemon.clone(), step(PENDING, classified)),
        (daemon.clone(), step(PENDING, r#""held""#)),
        // The builder sets the chief back to automatic.
        (builder, agent(r#"{"driver_set":null}"#)),
    ]
}

/// The fixture's log in the shape the build before PRD-83 wrote for this project: see the module.
/// Returns it and the rows it added, by their place in it from 1.
fn old_log(fixture: &[Row]) -> (Vec<(i64, String, String)>, Vec<i64>) {
    let mut log: Vec<(i64, String, String)> = Vec::new();
    let mut added = Vec::new();
    let mut handled = false;
    let chief_drivers: Vec<String> = fixture
        .iter()
        .filter(|r| r.3.starts_with(r#"{"driver_started":"#) && r.3.contains(CEO))
        .filter_map(|r| {
            let v: Value = serde_json::from_str(&r.3).ok()?;
            Some(v["driver_started"]["id"].as_str()?.to_owned())
        })
        .collect();
    for (seq, at, by, event) in fixture {
        let mut event = event.clone();
        if *seq == 2 {
            // The builder's first message, picked at an effort beyond the chief's range.
            assert!(event.contains(r#""route":"builder_to_ceo""#), "{event}");
            event = event.replacen(
                r#""in_reply_to":null"#,
                r#""in_reply_to":null,"effort":"max""#,
                1,
            );
        }
        if *seq == 5 {
            // The chief's first driver, started at that effort while the message waits.
            assert!(
                event.contains(CEO) && event.contains(r#""effort":"medium""#),
                "{event}"
            );
            event = event.replacen(r#""effort":"medium""#, r#""effort":"max""#, 1);
        }
        if event.starts_with(r#"{"agent_added":"#)
            && !event.contains(r#""driver":"#)
            && !added.is_empty()
        {
            // A lead added pinned, as `form_team` could add one then.
            event = event.replacen(
                r#"{"agent_added":{"#,
                &format!(r#"{{"agent_added":{{"driver":{PIN},"#),
                1,
            );
        }
        // The chief's next turn after the pin is given the decision delivered meanwhile.
        if !handled
            && !added.is_empty()
            && event.contains(r#""turn_started":{"given":["#)
            && chief_drivers.iter().any(|d| event.contains(d.as_str()))
        {
            event = event.replacen(r#""given":["#, &format!(r#""given":["{ITEM}","#), 1);
            handled = true;
        }
        log.push((*at, by.clone(), event));
        if *seq == 27 {
            assert!(
                log.last().unwrap().2.contains(DRIVER)
                    && log.last().unwrap().2.contains("turn_started")
            );
            for (who, e) in pin_events() {
                log.push((*at, who, e));
                added.push(log.len() as i64);
            }
        }
    }
    assert!(handled, "a later turn of the chief's is given the decision");
    (log, added)
}

#[test]
fn the_migration_takes_the_driver_pin_out_and_the_log_opens_as_it_was() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    fixture::restore(Path::new(FIXTURE), data);
    let project: PathBuf = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .next()
        .expect("the fixture's project");
    let db = x100_store::database_path(&project);
    let mut fixture_rows = rows(&db);
    let comment = fixture_rows
        .iter_mut()
        .find(|row| row.3.starts_with(r#"{"commented":"#))
        .expect("Fernleaf has a comment");
    let mut event: Value = serde_json::from_str(&comment.3).unwrap();
    event["commented"]["body"] = format!("The tool action was {ROUTINE}").into();
    comment.3 = event.to_string();
    let unpinned: Vec<_> = fixture_rows
        .iter()
        .map(|(_, at, by, event)| (*at, by.clone(), event.clone()))
        .collect();
    write(&db, &unpinned);
    let before = facts_but_length(data).expect("today's build reads the fixture");
    let (log, added) = old_log(&fixture_rows);
    write(&db, &log);

    // Before the script, today's build refuses the log.
    let refused = fixture::facts(data).expect_err("today's build cannot read the pin");
    eprintln!("before the script: {refused}");
    assert!(refused.contains("set_driver"), "{refused}");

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
        let _daemon = x100_store::open_daemon_log(data, clock()).expect("the daemon's log opens");
        let o = run(&python, data);
        assert_eq!(o.status.code(), Some(1), "{}", said(&o));
        assert!(said(&o).contains("daemon.lock is held"), "{}", said(&o));
    }
    assert_eq!(rows(&db), mine, "a refused run changes nothing");

    // An access grant needs an existing action when it folds. Its typed link cannot survive.
    let mut dangling = log.clone();
    let grant = serde_json::json!({
        "access_granted": {
            "path": "/outside", "kind": "folder", "access": "read_write",
            "given": { "request": { "action": ROUTINE } }
        }
    });
    serde_json::from_value::<ProjectEvent>(grant.clone()).expect("a typed access grant");
    dangling.push((
        log.last().unwrap().0,
        r#""builder""#.into(),
        grant.to_string(),
    ));
    write(&db, &dangling);
    let dangling_rows = rows(&db);
    let o = run(&python, data);
    assert_eq!(o.status.code(), Some(1), "{}", said(&o));
    assert!(
        said(&o).contains("access_granted.given.request.action"),
        "{}",
        said(&o)
    );
    assert_eq!(rows(&db), dangling_rows, "a dangling link changes nothing");
    assert!(!project.join("store.sqlite.pre-driver-set").exists());
    write(&db, &log);

    let o = run(&python, data);
    eprintln!("first run: {}", said(&o));
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(
        said(&o).contains(&format!(
            "replaced {} events (3 driver_set, {} of set_driver actions)",
            added.len() - 3,
            added.len() - 6
        )),
        "every pin event but the wait and the decision's item: {}",
        said(&o)
    );
    let after = rows(&db);
    assert_eq!(
        after.len(),
        mine.len(),
        "no row is dropped: the numbers stay"
    );
    let kept: Vec<&str> = [WAIT, ITEM].to_vec();
    for (was, now) in mine.iter().zip(&after) {
        let pin = added.contains(&was.0) && !kept.iter().any(|k| was.3.contains(k));
        if pin {
            assert_eq!(
                (was.0, was.1, &was.2),
                (now.0, now.1, &now.2),
                "same seq, time, actor"
            );
            let v: Value = serde_json::from_str(&now.3).unwrap();
            assert_eq!(v["removed"]["migration"], "2026-11-29", "{}", now.3);
            assert!(v["removed"]["what"].is_string(), "{}", now.3);
        } else {
            assert_eq!(was, now, "every other row is byte for byte as it was");
        }
    }
    assert_eq!(
        rows(&project.join("store.sqlite.pre-driver-set")),
        mine,
        "the copy is the log as it was"
    );

    // Today's build opens it, with the same state as the log with no pin.
    let opened = facts_but_length(data).expect("today's build opens the migrated log");
    let mut diff = Vec::new();
    fixture::differences(&before, &opened, "", &mut diff);
    assert!(diff.is_empty(), "the state reads as with no pin: {diff:#?}");

    let o = run(&python, data);
    eprintln!("second run: {}", said(&o));
    assert_eq!(o.status.code(), Some(0), "{}", said(&o));
    assert!(said(&o).contains("nothing to replace"), "{}", said(&o));
    assert_eq!(rows(&db), after, "a second run changes nothing");

    // The chief's stored start beyond its range opened. A new one is refused at append; with the
    // builder's chat pick at that effort, admission lets it through.
    let store = ProjectStore::open(&project, clock()).expect("the store opens");
    let state = store.log.state();
    let mut d: Driver = state
        .driver(first_chief_driver(&state))
        .unwrap()
        .driver
        .clone();
    d.id = DriverId::from_u128(1);
    d.effort = Effort::Max;
    match store
        .log
        .append(Actor::Daemon, ProjectEvent::DriverStarted(d.clone()))
    {
        Err(Error::Rejected(e)) => assert!(
            matches!(
                e.cause,
                Corrupt::OutOfRange {
                    effort: Effort::Max,
                    ..
                }
            ),
            "{e}"
        ),
        other => panic!("a new start beyond the chief's range is refused: {other:?}"),
    }
    let mut picked = state.clone();
    let next = |s: &x100_core::fold::ProjectState| Seq(s.seq().map_or(1, |q| q.0 + 1));
    let pick = Envelope {
        seq: next(&picked),
        at: Timestamp::from_millis(0),
        by: Actor::Builder,
        event: ProjectEvent::ChatPickSet(Some(ChatPick {
            effort: Some(Effort::Max),
            ..ChatPick::default()
        })),
    };
    picked.admit(&pick).unwrap();
    picked.apply(&pick).unwrap();
    let start = Envelope {
        seq: next(&picked),
        at: Timestamp::from_millis(0),
        by: Actor::Daemon,
        event: ProjectEvent::DriverStarted(d),
    };
    picked
        .admit(&start)
        .expect("the builder's pick lets the chief run beyond its range");
}

fn first_chief_driver(s: &x100_core::fold::ProjectState) -> DriverId {
    let ceo = s.project().unwrap().ceo;
    s.agent(ceo).unwrap().drivers[0]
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
