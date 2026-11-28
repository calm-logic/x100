//! The app against a daemon of another build, the one the owner ran on 2026-11-14, whose answer to
//! a hello is played here: the window opens at once, and where it would show the projects it says
//! which builds differ and what to do, and shows nothing read from that daemon.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::TestAppContext;
use old_daemon::old_daemon;
use x100_client::{Client, Options};
use x100_proto::BUILD;

#[test]
fn a_daemon_of_another_build_is_named_where_the_projects_would_be() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    old_daemon(&socket);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (client, ready) = {
        let _inside = runtime.enter();
        Client::start(Options::new(&socket, "x100-app"))
    };

    let cx = TestAppContext::single();
    let failed = Rc::new(Cell::new(false));
    let window = cx
        .update(|cx| x100_app::open_main(cx, client, ready, Arc::new(|_, _| {}), failed.clone()))
        .expect("a window");
    let until = Instant::now() + Duration::from_secs(30);
    let shown = loop {
        cx.run_until_parked();
        let says = cx
            .read(|cx| window.read(cx).unwrap().says(cx))
            .expect("the window says something where the projects would be")
            .to_string();
        // Connecting says what it waits for after a while; the answer is something else.
        if !says.starts_with("Connecting to the daemon…") {
            break says;
        }
        assert!(
            Instant::now() < until,
            "the daemon's answer never reached the window"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(failed.get(), "the app fails once the window closes");
    assert_eq!(
        shown,
        format!(
            "This x100 is build {BUILD} and the daemon is a build of protocol 1, from before \
             builds were compared, and they must be the same build: stop the daemon (x100d) and \
             start x100 again, which starts the daemon built with it."
        )
    );
}
