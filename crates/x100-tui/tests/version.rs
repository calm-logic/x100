mod common;

use common::*;
use x100_proto::{BUILD, VERSION};
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

#[test]
fn settings_end_with_the_version_and_the_build() {
    let run = Run::start();
    let project = run.fernleaf_project();
    let mut screen = run.tui_sized(Remember::none(), 200, 200);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Settings);
    let tag = format!("x100 {VERSION} · build {BUILD}");
    let text = screen.wait_for("Settings show the version", |t| t.contains(&tag));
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
