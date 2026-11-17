//! Logs stored by earlier builds still read: every fixture under `tests/stored_logs/<build>/` is
//! put into a data directory as it was stored, opened as the daemon opens it, and must fold to
//! the facts the build that wrote it folded. Every stored row must also read into today's types
//! without losing a field. A missing default fails the open; a field dropped or read as something
//! else fails the row check; a default that changes what the log means fails the facts. See
//! `CONTRIBUTING.md` for adding a fixture.

#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stored_logs");

/// Each fixture: `<build>/<scenario>`, sorted.
fn fixtures() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for build in dirs(Path::new(FIXTURES)) {
        out.extend(dirs(&build));
    }
    out.sort();
    out
}

fn dirs(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect()
}

#[test]
fn every_stored_log_from_an_earlier_build_folds_to_what_its_build_folded() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no fixtures under {FIXTURES}");
    let mut failed = Vec::new();
    for f in &fixtures {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f.join(fixture::FACTS)).unwrap())
                .unwrap();
        // A fixture that says nothing would pass whatever today's code reads.
        let projects = stored["projects"].as_object().map_or(0, |p| p.len());
        assert!(
            stored["daemon"]["events"].as_u64() > Some(0) && projects > 0,
            "{name} holds no project"
        );
        failed.extend(
            fixture::dropped(f)
                .into_iter()
                .map(|d| format!("{name}: {d}")),
        );
        let data = tempfile::tempdir().unwrap();
        fixture::restore(f, data.path());
        match fixture::facts(data.path()) {
            Err(e) => failed.push(format!("{name}: {e}")),
            Ok(found) => {
                let mut diff = Vec::new();
                fixture::differences(&stored, &found, "", &mut diff);
                failed.extend(diff.into_iter().map(|d| format!("{name}: {d}")));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} differences across {} fixtures, which do not read as their build read them:\n{}",
        failed.len(),
        fixtures.len(),
        failed.join("\n")
    );
}
