//! The foot of the terminal's Settings names x100's version and build, in the same words as the
//! app's, so a builder reporting a problem from either client can say which x100 they run.

mod common;

use common::*;
use x100_proto::{BUILD, VERSION};
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

#[test]
fn settings_end_with_the_version_and_the_build() {
    let run = Run::start();
    let project = run.fernleaf_project();
    // Tall enough for the whole of Settings, so its last line is on the screen.
    let mut screen = run.tui_sized(Remember::none(), 200, 200);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);
    let tag = format!("x100 {VERSION} · build {BUILD}");
    let text = screen.wait_for(&run.rt, "Settings show the version", |t| t.contains(&tag));
    assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
    assert!(
        !VERSION.is_empty() && BUILD.len() == 12,
        "{VERSION} {BUILD}"
    );
    // The screen's last row is the key help; the page's last line is the one above it.
    let last = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rev()
        .nth(1)
        .unwrap_or_default();
    assert!(
        last.contains(&tag),
        "the tag is the page's last line:\n{text}"
    );
}
