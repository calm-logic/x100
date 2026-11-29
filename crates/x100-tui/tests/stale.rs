//! The full screen when the daemon it follows goes away, or is started again from another build:
//! it says so above whatever it shows, with how to recover, and nothing it holds passes for the
//! daemon's state now. Once the daemon of its build is back, the notice goes and the screen
//! follows it again.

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

    // Gone: the screen says so at once, on the next draw after the connection went.
    run.daemon.stop_now();
    let text = screen.wait_for(&run.rt, "the screen says the connection is lost", |s| {
        s.contains(LOST)
    });
    assert!(text.contains(RECOVER), "{text}");

    // Another build takes the socket: the client is told so when it next tries.
    old_daemon::old_daemon(&run.daemon.socket());
    let text = screen.wait_for(
        &run.rt,
        "the screen says the daemon is another build",
        |s| s.contains(OTHER),
    );
    assert!(text.contains(RECOVER) && !text.contains(LOST), "{text}");

    // Its own build is back on the same data: the notice goes.
    std::fs::remove_file(run.daemon.socket()).unwrap();
    run.daemon.start_again();
    let text = screen.wait_for(&run.rt, "the notice goes once the daemon is back", |s| {
        !s.contains(LOST) && !s.contains(OTHER)
    });
    assert!(run.client.stale().is_none(), "{text}");
}
