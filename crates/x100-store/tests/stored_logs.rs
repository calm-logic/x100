#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stored_logs");

fn fixtures() -> Vec<PathBuf> {
    let dirs = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect()
    };
    let mut out: Vec<_> = dirs(Path::new(FIXTURES))
        .iter()
        .flat_map(|build| dirs(build))
        .collect();
    out.sort();
    out
}

#[test]
fn the_daemon_reopens_histories_from_0_1_0_onward() {
    let fixtures = fixtures();
    for scenario in [
        "conversations",
        "fernleaf",
        "harness",
        "held",
        "needs",
        "remote",
        "terminal",
    ] {
        let baseline = Path::new(FIXTURES).join("0.1.0").join(scenario);
        assert!(
            fixtures.contains(&baseline),
            "missing 0.1.0 history for {scenario}"
        );
    }
    let mut failed = Vec::new();
    let mut total = fixture::Rows::default();
    for path in &fixtures {
        let name = path.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(path, data.path());
        let open = || fixture::facts(data.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let found = open();
        assert_eq!(found, open(), "{name}: reopening changed the history");
        let recorded: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path.join(fixture::FACTS)).unwrap())
                .unwrap();
        failed.extend(
            fixture::dropped(path)
                .into_iter()
                .map(|d| format!("{name}: {d}")),
        );
        let mut diff = Vec::new();
        fixture::differences(&recorded, &found, "", &mut diff);
        failed.extend(diff.into_iter().map(|d| format!("{name}: {d}")));
        let rows = fixture::rows(path);
        total.daemon += rows.daemon;
        total.events += rows.events;
        total.thread_items += rows.thread_items;
        total.terminal += rows.terminal;
    }
    assert!(
        failed.is_empty(),
        "{} differences across {} fixtures, which do not read as they were written:\n{}",
        failed.len(),
        fixtures.len(),
        failed.join("\n")
    );
    assert!(
        total.daemon > 0,
        "no fixture holds a row of the daemon's log"
    );
    assert!(total.events > 0, "no fixture holds a project event");
    assert!(total.thread_items > 0, "no fixture holds a thread item");
    assert!(total.terminal > 0, "no fixture holds a terminal chunk");
}

#[test]
fn new_daemon_and_project_events_append_to_the_release_history() {
    use std::sync::Arc;
    use x100_core::event::{DaemonEvent, ProjectEvent};
    use x100_core::party::Actor;
    use x100_core::settings::DaemonSetting;
    use x100_core::time::{FakeClock, Timestamp};
    use x100_store::{ProjectStore, open_daemon_log, project_dir};

    let data = tempfile::tempdir().unwrap();
    fixture::restore(&Path::new(FIXTURES).join("0.1.0/fernleaf"), data.path());
    let clock = Arc::new(FakeClock::new(Timestamp::from_millis(2_000_000_000_000)));
    let daemon = || open_daemon_log(data.path(), clock.clone()).unwrap();
    let log = daemon();
    let id = log.state().projects().next().unwrap().0;
    let mut history = log.read_after(None, 100_000).unwrap();
    assert!(!history.is_empty());
    history.push(
        log.append(
            Actor::Builder,
            DaemonEvent::SettingChanged(DaemonSetting::RetireAfterTasks(37)),
        )
        .unwrap(),
    );
    drop(log);
    let reopened = daemon();
    assert_eq!(reopened.read_after(None, 100_000).unwrap(), history);
    assert_eq!(reopened.state().settings().retire_after_tasks, 37);
    drop(reopened);

    let project = || ProjectStore::open(&project_dir(data.path(), id), clock.clone()).unwrap();
    let store = project();
    let mut events = store.log.read_after(None, 100_000).unwrap();
    assert!(!events.is_empty());
    events.push(
        store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::PreviewSet {
                    url: "http://127.0.0.1:8123/".into(),
                },
            )
            .unwrap(),
    );
    let expected = store.log.state();
    drop(store);
    let reopened = project();
    assert_eq!(reopened.log.read_after(None, 100_000).unwrap(), events);
    assert_eq!(reopened.log.state(), expected);
    drop(reopened);

    let saved = tempfile::tempdir().unwrap();
    let scenario = saved.path().join("continued");
    fixture::dump(data.path(), &scenario, &[]);
    let copy = tempfile::tempdir().unwrap();
    fixture::restore(&scenario, copy.path());
    assert_eq!(
        fixture::facts(copy.path()).unwrap(),
        fixture::facts(data.path()).unwrap()
    );
}
