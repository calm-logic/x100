#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

mod common;

use common::*;
use x100_tui::remember::Remember;

const LOST: &str = "The connection to the daemon is lost";
const OTHER: &str = "The daemon now runs another build";
const RECOVER: &str = "start x100 again";

#[test]
fn the_full_screen_says_the_daemon_is_gone_or_another_build_until_its_own_is_back() {
    let mut run = Run::start();
    let mut screen = run.tui(Remember::in_dir(None));
    let text = screen.text();
    assert!(!text.contains(LOST) && !text.contains(OTHER), "{text}");

    run.daemon.stop_now();
    let text = screen.wait_for("the screen says the connection is lost", |s| {
        s.contains(LOST)
    });
    assert!(text.contains(RECOVER), "{text}");

    old_daemon::old_daemon(&run.daemon.socket());
    let text = screen.wait_for("the screen says the daemon is another build", |s| {
        s.contains(OTHER)
    });
    assert!(text.contains(RECOVER) && !text.contains(LOST), "{text}");

    std::fs::remove_file(run.daemon.socket()).unwrap();
    run.daemon.start_again();
    let text = screen.wait_for("the notice goes once the daemon is back", |s| {
        !s.contains(LOST) && !s.contains(OTHER)
    });
    assert!(run.client.stale().is_none(), "{text}");
}
