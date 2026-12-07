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
fn a_build_reads_every_kind_of_row_it_wrote() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no fixtures under {FIXTURES}");
    let mut failed = Vec::new();
    let mut total = fixture::Rows::default();
    for path in &fixtures {
        let name = path.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(path, data.path());
        let replay = fixture::Replay::open(data.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let found = replay.facts().unwrap_or_else(|e| panic!("{name}: {e}"));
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
