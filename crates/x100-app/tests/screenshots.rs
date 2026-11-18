//! Every script that starts the real app for a capture keeps its notifications off the desktop it
//! inherits: it sources `screenshots/lib.sh` before it starts `x100-app`, and that turns the app's
//! desktop notifications off, unless the script makes a session bus of its own.

use std::path::Path;

use x100_app::session::{NOTIFICATIONS_ENV, notifications_allowed};

const SOURCED: &str = r#". "$here/lib.sh""#;

fn scripts() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("screenshots");
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sh"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// The line that starts the app: a command, not a comment or a check that the file is there.
fn starts_app(line: &str) -> bool {
    let line = line.trim_start();
    !line.starts_with('#') && line.contains(r#"/x100-app" --"#)
}

#[test]
fn every_script_that_starts_the_app_sources_lib_sh_first() {
    let mut starting = 0;
    for (name, text) in scripts() {
        let Some(start) = text.lines().position(starts_app) else {
            continue;
        };
        starting += 1;
        let sourced = text.lines().position(|l| l.trim() == SOURCED);
        assert!(
            sourced.is_some_and(|s| s < start),
            "{name} starts x100-app without sourcing lib.sh first"
        );
        assert!(
            !text.contains(&format!("unset {NOTIFICATIONS_ENV}")),
            "{name} turns notifications back on by itself: use lib.sh's private_bus"
        );
    }
    assert!(starting >= 6, "the scripts that start the app were found");
}

#[test]
fn lib_sh_turns_the_apps_notifications_off_and_the_app_honours_it() {
    let lib = scripts()
        .into_iter()
        .find(|(name, _)| name == "lib.sh")
        .map(|(_, text)| text)
        .expect("screenshots/lib.sh");
    let off = format!("export {NOTIFICATIONS_ENV}=off");
    assert!(lib.lines().any(|l| l.trim() == off), "lib.sh exports {off}");
    assert!(!notifications_allowed(Some("off".as_ref())));
    assert!(notifications_allowed(None));
}
