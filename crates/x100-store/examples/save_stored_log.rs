//! Makes a stored-log fixture from what a test's daemon kept, with the current build:
//!
//! ```text
//! save_stored_log KEPT FIXTURE
//! ```
//!
//! `KEPT` is a directory x100d's tests wrote with `X100_KEEP_STORES` set; `FIXTURE` is the new
//! fixture. Paths of this machine are replaced by neutral ones, and the facts are what this build
//! folds from the fixture as written. `scripts/save-stored-log` runs it; see there.

#[path = "../tests/stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [kept, to] = args.as_slice() else {
        eprintln!("usage: save_stored_log KEPT FIXTURE");
        std::process::exit(2);
    };
    let roots: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept.join("kept.json")).unwrap()).unwrap();
    let env_dir = PathBuf::from(roots["env_dir"].as_str().expect("the test's directory"));
    // The test's directory is `<target>/tmp/<name>`.
    let target = env_dir.parent().and_then(Path::parent).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = source.canonicalize().unwrap();
    let mut rename: Vec<(String, String)> = vec![
        (text(&env_dir), "/work/test".into()),
        (text(target), "/work/target".into()),
        (text(&source), "/work/x100".into()),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        rename.push((text(Path::new(&home)), "/home/builder".into()));
    }
    // A title or a line clipped for its length can end inside one of those paths, so a path cut
    // off by the clip's ellipsis is replaced too, by its stand-in cut off the same way.
    let clipped: Vec<(String, String)> = rename
        .iter()
        .flat_map(|(from, to)| {
            from.char_indices()
                .map(|(i, _)| i)
                .filter(|&i| i >= MIN_CLIPPED)
                .map(move |i| (format!("{}…", &from[..i]), format!("{to}…")))
        })
        .collect();
    rename.extend(clipped);
    // A path inside another is replaced first, so the outer one's stand-in does not swallow it.
    rename.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));

    std::fs::create_dir_all(to).unwrap();
    fixture::dump(kept, to, &rename);

    let replayed = tempfile::tempdir().unwrap();
    fixture::restore(to, replayed.path());
    let facts = fixture::facts(replayed.path()).unwrap_or_else(|e| panic!("{e}"));
    let text = serde_json::to_string_pretty(&facts).unwrap() + "\n";
    std::fs::write(to.join(fixture::FACTS), text).unwrap();
    println!("saved {}", to.display());
}

/// The shortest clipped path replaced: long enough that `/home/x…` is a path, not prose.
const MIN_CLIPPED: usize = 6;

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
