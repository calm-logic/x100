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

const TAKES_SHOTS: &str = r#"
set -euo pipefail
here=$1 work=$2 out=$2 app=$$
. "$here/lib.sh"
settled() { :; }
grab() { printf '%s' "$next" >"$work/$1.xwd"; }
ffmpeg() { : >"${!#}"; }
"#;

fn shots(then: &str) -> (bool, String, Vec<String>) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("screenshots");
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("app.log"), "INFO started\n").unwrap();
    let ran = std::process::Command::new("bash")
        .args(["-c", &format!("{TAKES_SHOTS}{then}"), "capture"])
        .args([&here, work.path()])
        .env("TMPDIR", work.path())
        .output()
        .expect("bash runs");
    let mut taken: Vec<String> = std::fs::read_dir(work.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".png"))
        .collect();
    taken.sort();
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    (ran.status.success(), said, taken)
}

#[test]
fn a_shot_is_refused_when_it_repeats_one_or_the_app_does_not_show_the_daemon() {
    let wide = "next=$(head -c 2000 /dev/zero | tr '\\0' a); shot one\n";
    let other = "next=$(head -c 2000 /dev/zero | tr '\\0' b); shot two\n";
    let (ok, said, taken) = shots(&format!("{wide}{other}"));
    assert!(ok, "{said}");
    assert_eq!(taken, ["one.png", "two.png"]);

    let (ok, said, taken) = shots(&format!("{wide}{other}shot three\n"));
    assert!(!ok);
    assert!(said.contains("three shows the same as two"), "{said}");
    assert_eq!(taken, ["one.png", "two.png"]);

    let mismatch =
        "echo 'x100-app: This x100 is build a and the daemon is build b' >>$work/app.log\n";
    let (ok, said, taken) = shots(&format!("{mismatch}{wide}"));
    assert!(!ok);
    assert!(said.contains("does not show this daemon"), "{said}");
    assert!(taken.is_empty(), "{taken:?}");

    let (ok, said, taken) = shots(&format!("sleep 0 & app=$!; wait $app\n{wide}"));
    assert!(!ok);
    assert!(said.contains("the app ended"), "{said}");
    assert!(taken.is_empty(), "{taken:?}");
}
