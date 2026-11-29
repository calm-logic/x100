//! The window when the daemon it follows goes away, or is started again from another build: a
//! notice above everything says so, with how to recover, in the words the terminal and the MCP
//! server use. Once the daemon of its build is back, the notice goes.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

mod common;

use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::shell::Shell;

const LOST: &str = "The connection to the daemon is lost";
const OTHER: &str = "The daemon now runs another build";
const RECOVER: &str = "quit the app and open it again";

fn notice(window: WindowHandle<Shell>, vcx: &mut VisualTestContext) -> Option<String> {
    vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .session()
            .read(cx)
            .connection_notice()
    })
}

#[test]
fn the_window_says_the_daemon_is_gone_or_another_build_until_its_own_is_back() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    let (window, mut vcx) = run.open(client);
    pump_until(&mut vcx, "the window is on the project", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()) == Some(project)
    });
    assert_eq!(notice(window, &mut vcx), None);
    assert!(bounds(&mut vcx, "connection-notice").is_none());

    // Gone.
    run.daemon.stop();
    pump_until(&mut vcx, "the window says the connection is lost", |vcx| {
        notice(window, vcx).is_some_and(|n| n.contains(LOST))
            && bounds(vcx, "connection-notice").is_some()
    });
    let said = notice(window, &mut vcx).unwrap();
    assert!(said.contains(RECOVER), "{said}");

    // Another build takes the socket.
    old_daemon::old_daemon(&run.daemon.socket());
    pump_until(
        &mut vcx,
        "the window says the daemon is another build",
        |vcx| notice(window, vcx).is_some_and(|n| n.contains(OTHER)),
    );
    let said = notice(window, &mut vcx).unwrap();
    assert!(said.contains(RECOVER) && !said.contains(LOST), "{said}");

    // Its own build is back on the same data.
    std::fs::remove_file(run.daemon.socket()).unwrap();
    run.daemon.restart(START);
    pump_until(&mut vcx, "the notice goes once the daemon is back", |vcx| {
        notice(window, vcx).is_none() && bounds(vcx, "connection-notice").is_none()
    });
}
